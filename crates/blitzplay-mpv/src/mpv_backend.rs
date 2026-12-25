#![cfg(feature = "mpv-native")]

use crate::config::MpvConfig;
use crate::lavfi::{build_audio_filter_chain, parse_chapter_list_json, parse_track_list_json};
use crate::surface::SharedFrameBuffer;
use crate::sw_render::MpvSwRenderer;
use blitzplay_core::{
    AbLoop, AspectMode, EngineError, EngineResult, EqConfig, MediaSource, PlaybackBackend,
    PlaybackState, PlaybackStatus, PlayerEvent, SpatializerConfig, VideoEffectsConfig, VideoFrame,
};
use libmpv2::{
    events::{Event, PropertyData},
    Format, Mpv,
};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const PROP_TIME_POS: u64 = 1;
const PROP_DURATION: u64 = 2;
const PROP_PAUSE: u64 = 3;
const PROP_MEDIA_TITLE: u64 = 4;
const PROP_TRACK_LIST: u64 = 5;
const PROP_CHAPTER_LIST: u64 = 6;

const DEFAULT_SW_WIDTH: u32 = 1280;
const DEFAULT_SW_HEIGHT: u32 = 720;
const MAX_SW_WIDTH: u32 = 3840;
const MAX_SW_HEIGHT: u32 = 2160;

fn map_mpv_err(err: libmpv2::Error) -> EngineError {
    EngineError::Backend(format!("libmpv2 error: {err:?}"))
}

fn query_render_dimensions(mpv: &Mpv) -> (u32, u32) {
    let w = mpv
        .get_property::<i64>("video-params/w")
        .or_else(|_| mpv.get_property::<i64>("dwidth"))
        .ok()
        .filter(|&v| v > 0)
        .map(|v| (v as u32).clamp(1, MAX_SW_WIDTH))
        .unwrap_or(DEFAULT_SW_WIDTH);
    let h = mpv
        .get_property::<i64>("video-params/h")
        .or_else(|_| mpv.get_property::<i64>("dheight"))
        .ok()
        .filter(|&v| v > 0)
        .map(|v| (v as u32).clamp(1, MAX_SW_HEIGHT))
        .unwrap_or(DEFAULT_SW_HEIGHT);
    (w, h)
}

/// Production `libmpv2` (v7.0.1+) playback backend implementing [`PlaybackBackend`].
///
/// Automatically spawns a background software render pump thread when `vo=libmpv`
/// is active, publishing decoded RGBA8 frames into [`SharedFrameBuffer`] on each
/// libmpv update callback and joining cleanly before `Arc<Mpv>` drops.
pub struct MpvBackend {
    sw_render_shutdown: Arc<AtomicBool>,
    sw_render_wake: Arc<(Mutex<bool>, Condvar)>,
    sw_render_thread: Option<JoinHandle<()>>,
    mpv: Arc<Mpv>,
    state: PlaybackState,
    frame_buffer: SharedFrameBuffer,
}

impl MpvBackend {
    pub fn new(config: MpvConfig) -> EngineResult<Self> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", config.vo.as_str())?;
            init.set_option("hwdec", config.hwdec.as_mpv_str())?;
            init.set_option("ytdl", if config.ytdl { "yes" } else { "no" })?;
            init.set_option("sub-font", config.sub_font.as_str())?;
            init.set_option("sub-ass-shaper", config.sub_ass_shaper.as_str())?;
            init.set_option(
                "demuxer-max-bytes",
                format!("{}MiB", config.demuxer_max_bytes_mib),
            )?;
            if let Some(ref ytdl_path) = config.ytdl_path {
                init.set_option("script-opts", format!("ytdl_hook-ytdl_path={ytdl_path}"))?;
            }
            Ok(())
        })
        .map_err(map_mpv_err)?;

        mpv.observe_property("time-pos", Format::Double, PROP_TIME_POS)
            .map_err(map_mpv_err)?;
        mpv.observe_property("duration", Format::Double, PROP_DURATION)
            .map_err(map_mpv_err)?;
        mpv.observe_property("pause", Format::Flag, PROP_PAUSE)
            .map_err(map_mpv_err)?;
        mpv.observe_property("media-title", Format::String, PROP_MEDIA_TITLE)
            .map_err(map_mpv_err)?;
        mpv.observe_property("track-list", Format::String, PROP_TRACK_LIST)
            .map_err(map_mpv_err)?;
        mpv.observe_property("chapter-list", Format::String, PROP_CHAPTER_LIST)
            .map_err(map_mpv_err)?;

        let mpv = Arc::new(mpv);
        let frame_buffer = SharedFrameBuffer::new();
        let sw_render_shutdown = Arc::new(AtomicBool::new(false));
        let sw_render_wake = Arc::new((Mutex::new(false), Condvar::new()));

        let sw_render_thread = if let Ok(mut renderer) =
            MpvSwRenderer::new(Arc::clone(&mpv), frame_buffer.clone(), true)
        {
            let wake_cb = Arc::clone(&sw_render_wake);
            renderer.set_update_callback(move || {
                let (lock, cvar) = &*wake_cb;
                if let Ok(mut dirty) = lock.lock() {
                    *dirty = true;
                    cvar.notify_one();
                }
            });

            let mpv_for_thread = Arc::clone(&mpv);
            let shutdown_for_thread = Arc::clone(&sw_render_shutdown);
            let wake_for_thread = Arc::clone(&sw_render_wake);

            thread::Builder::new()
                .name("blitzplay-mpv-sw-render".into())
                .spawn(move || {
                    let (lock, cvar) = &*wake_for_thread;
                    while !shutdown_for_thread.load(Ordering::Acquire) {
                        {
                            let Ok(mut dirty) = lock.lock() else {
                                break;
                            };
                            if !*dirty && !shutdown_for_thread.load(Ordering::Acquire) {
                                let Ok((guard, _)) =
                                    cvar.wait_timeout(dirty, Duration::from_millis(50))
                                else {
                                    break;
                                };
                                dirty = guard;
                            }
                            *dirty = false;
                        }

                        if shutdown_for_thread.load(Ordering::Acquire) {
                            break;
                        }

                        let (w, h) = query_render_dimensions(&mpv_for_thread);
                        let pts_ms = mpv_for_thread
                            .get_property::<f64>("time-pos")
                            .ok()
                            .filter(|v| v.is_finite())
                            .map(|s| (s * 1000.0) as i64)
                            .unwrap_or(0);
                        let _ = renderer.render_if_needed(w, h, pts_ms);
                    }
                    // Explicitly drop `MpvSwRenderer` inside the worker thread before
                    // `MpvBackend::drop` finishes joining and releases `Arc<Mpv>`.
                    drop(renderer);
                })
                .ok()
        } else {
            None
        };

        Ok(Self {
            sw_render_shutdown,
            sw_render_wake,
            sw_render_thread,
            mpv,
            state: PlaybackState::default(),
            frame_buffer,
        })
    }

    /// Returns a cloneable handle to the shared RGBA8 frame mailbox.
    pub fn frame_buffer(&self) -> SharedFrameBuffer {
        self.frame_buffer.clone()
    }

    /// Creates a software [`MpvSwRenderer`] wired directly to this backend's [`SharedFrameBuffer`].
    pub fn create_sw_renderer(&self, advanced_control: bool) -> EngineResult<MpvSwRenderer> {
        MpvSwRenderer::new(
            Arc::clone(&self.mpv),
            self.frame_buffer.clone(),
            advanced_control,
        )
    }

    fn apply_audio_filters(&self) -> EngineResult<()> {
        let chain = build_audio_filter_chain(&self.state.eq, &self.state.spatializer);
        self.mpv.set_property("af", chain).map_err(map_mpv_err)
    }
}

impl Drop for MpvBackend {
    fn drop(&mut self) {
        self.sw_render_shutdown.store(true, Ordering::Release);
        let (lock, cvar) = &*self.sw_render_wake;
        if let Ok(mut dirty) = lock.lock() {
            *dirty = true;
            cvar.notify_all();
        }
        if let Some(handle) = self.sw_render_thread.take() {
            let _ = handle.join();
        }
    }
}

impl PlaybackBackend for MpvBackend {
    fn backend_name(&self) -> &'static str {
        "libmpv2"
    }

    fn load(&mut self, source: MediaSource) -> EngineResult<()> {
        let uri = source.as_uri();
        if uri.trim().is_empty() {
            return Err(EngineError::InvalidSource("empty media source".into()));
        }
        self.mpv
            .command("loadfile", &[uri.as_str(), "replace"])
            .map_err(map_mpv_err)?;
        self.state.source = Some(source);
        self.state.status = PlaybackStatus::Loading;
        Ok(())
    }

    fn play(&mut self) -> EngineResult<()> {
        self.mpv.set_property("pause", false).map_err(map_mpv_err)?;
        self.state.status = PlaybackStatus::Playing;
        Ok(())
    }

    fn pause(&mut self) -> EngineResult<()> {
        self.mpv.set_property("pause", true).map_err(map_mpv_err)?;
        self.state.status = PlaybackStatus::Paused;
        Ok(())
    }

    fn toggle_play(&mut self) -> EngineResult<()> {
        if self.state.status == PlaybackStatus::Playing {
            self.pause()
        } else {
            self.play()
        }
    }

    fn stop(&mut self) -> EngineResult<()> {
        self.mpv.command("stop", &[]).map_err(map_mpv_err)?;
        self.frame_buffer.clear();
        self.state.status = PlaybackStatus::Idle;
        self.state.position_secs = 0.0;
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> EngineResult<()> {
        if !seconds.is_finite() {
            return Err(EngineError::InvalidParameter {
                name: "seconds",
                reason: "must be finite".into(),
            });
        }
        let target = format!("{:.3}", seconds.max(0.0));
        self.mpv
            .command("seek", &[target.as_str(), "absolute"])
            .map_err(map_mpv_err)?;
        self.state.position_secs = seconds.max(0.0);
        Ok(())
    }

    fn set_volume(&mut self, volume_pct: f64) -> EngineResult<()> {
        let clamped = volume_pct.clamp(0.0, 200.0);
        self.mpv
            .set_property("volume", clamped)
            .map_err(map_mpv_err)?;
        self.state.volume_pct = clamped;
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> EngineResult<()> {
        self.mpv.set_property("mute", muted).map_err(map_mpv_err)?;
        self.state.muted = muted;
        Ok(())
    }

    fn set_speed(&mut self, speed: f64) -> EngineResult<()> {
        if !speed.is_finite() || speed <= 0.0 {
            return Err(EngineError::InvalidParameter {
                name: "speed",
                reason: "must be finite and > 0".into(),
            });
        }
        let clamped = speed.clamp(0.25, 4.0);
        self.mpv
            .set_property("speed", clamped)
            .map_err(map_mpv_err)?;
        self.state.speed = clamped;
        Ok(())
    }

    fn set_aspect(&mut self, aspect: AspectMode) -> EngineResult<()> {
        self.mpv
            .set_property("video-aspect-override", aspect.as_mpv_override())
            .map_err(map_mpv_err)?;
        self.state.aspect = aspect;
        Ok(())
    }

    fn set_ab_loop(&mut self, ab_loop: AbLoop) -> EngineResult<()> {
        match ab_loop.a_secs {
            Some(a) => self.mpv.set_property("ab-loop-a", a).map_err(map_mpv_err)?,
            None => self
                .mpv
                .set_property("ab-loop-a", "no")
                .map_err(map_mpv_err)?,
        }
        match ab_loop.b_secs {
            Some(b) => self.mpv.set_property("ab-loop-b", b).map_err(map_mpv_err)?,
            None => self
                .mpv
                .set_property("ab-loop-b", "no")
                .map_err(map_mpv_err)?,
        }
        self.state.ab_loop = ab_loop;
        Ok(())
    }

    fn select_audio_track(&mut self, track_id: Option<i64>) -> EngineResult<()> {
        match track_id {
            Some(id) => self.mpv.set_property("aid", id).map_err(map_mpv_err),
            None => self.mpv.set_property("aid", "no").map_err(map_mpv_err),
        }
    }

    fn select_subtitle_track(&mut self, track_id: Option<i64>) -> EngineResult<()> {
        match track_id {
            Some(id) => self.mpv.set_property("sid", id).map_err(map_mpv_err),
            None => self.mpv.set_property("sid", "no").map_err(map_mpv_err),
        }
    }

    fn add_subtitle_file(&mut self, path: &Path) -> EngineResult<()> {
        let p = path.to_string_lossy();
        self.mpv
            .command("sub-add", &[p.as_ref(), "select"])
            .map_err(map_mpv_err)
    }

    fn set_subtitle_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()> {
        self.mpv
            .set_property("sub-delay", f64::from(delay_ms) / 1000.0)
            .map_err(map_mpv_err)?;
        self.state.subtitle_delay_ms = delay_ms;
        Ok(())
    }

    fn set_audio_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()> {
        self.mpv
            .set_property("audio-delay", f64::from(delay_ms) / 1000.0)
            .map_err(map_mpv_err)?;
        self.state.audio_delay_ms = delay_ms;
        Ok(())
    }

    fn set_eq(&mut self, eq: EqConfig) -> EngineResult<()> {
        self.state.eq = eq.clamped();
        self.apply_audio_filters()
    }

    fn set_spatializer(&mut self, spatializer: SpatializerConfig) -> EngineResult<()> {
        self.state.spatializer = spatializer;
        self.apply_audio_filters()
    }

    fn set_video_effects(&mut self, effects: VideoEffectsConfig) -> EngineResult<()> {
        self.mpv
            .set_property("brightness", i64::from(effects.brightness.clamp(-100, 100)))
            .map_err(map_mpv_err)?;
        self.mpv
            .set_property("contrast", i64::from(effects.contrast.clamp(-100, 100)))
            .map_err(map_mpv_err)?;
        self.mpv
            .set_property("saturation", i64::from(effects.saturation.clamp(-100, 100)))
            .map_err(map_mpv_err)?;
        self.mpv
            .set_property("gamma", i64::from(effects.gamma.clamp(-100, 100)))
            .map_err(map_mpv_err)?;
        self.mpv
            .set_property("video-rotate", i64::from(effects.rotation_deg % 360))
            .map_err(map_mpv_err)?;
        self.state.video_effects = effects;
        Ok(())
    }

    fn take_snapshot(&mut self, output_path: &Path) -> EngineResult<()> {
        let p = output_path.to_string_lossy();
        self.mpv
            .command("screenshot-to-file", &[p.as_ref(), "subtitles"])
            .map_err(map_mpv_err)
    }

    fn poll_events(&mut self) -> Vec<PlayerEvent> {
        let mut out = Vec::new();
        while let Some(ev) = self.mpv.wait_event(0.0) {
            match ev {
                Ok(Event::EndFile(_)) => {
                    self.state.status = PlaybackStatus::Ended;
                    out.push(PlayerEvent::EndOfFile);
                }
                Ok(Event::PropertyChange {
                    reply_userdata,
                    change,
                    ..
                }) => match (reply_userdata, change) {
                    (PROP_TIME_POS, PropertyData::Double(pos)) => {
                        self.state.position_secs = pos;
                        out.push(PlayerEvent::PositionUpdated {
                            position_secs: pos,
                            duration_secs: self.state.duration_secs,
                        });
                    }
                    (PROP_DURATION, PropertyData::Double(dur)) => {
                        self.state.duration_secs = dur;
                        out.push(PlayerEvent::PositionUpdated {
                            position_secs: self.state.position_secs,
                            duration_secs: dur,
                        });
                    }
                    (PROP_PAUSE, PropertyData::Flag(paused)) => {
                        let status = if paused {
                            PlaybackStatus::Paused
                        } else {
                            PlaybackStatus::Playing
                        };
                        self.state.status = status;
                        out.push(PlayerEvent::StatusChanged(status));
                    }
                    (PROP_MEDIA_TITLE, PropertyData::Str(title)) => {
                        self.state.title = title.to_string();
                        out.push(PlayerEvent::MediaTitleChanged(self.state.title.clone()));
                    }
                    (PROP_TRACK_LIST, PropertyData::Str(json)) => {
                        if let Ok(tracks) = parse_track_list_json(json) {
                            self.state.tracks = tracks.clone();
                            out.push(PlayerEvent::TracksChanged(tracks));
                        }
                    }
                    (PROP_CHAPTER_LIST, PropertyData::Str(json)) => {
                        if let Ok(chapters) = parse_chapter_list_json(json) {
                            self.state.chapters = chapters.clone();
                            out.push(PlayerEvent::ChaptersChanged(chapters));
                        }
                    }
                    _ => {}
                },
                Err(err) => out.push(PlayerEvent::Error(format!("{err:?}"))),
                _ => {}
            }
        }
        out
    }

    fn latest_frame(&self) -> Option<VideoFrame> {
        self.frame_buffer.latest()
    }

    fn state(&self) -> PlaybackState {
        self.state.clone()
    }
}

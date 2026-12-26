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
    mpv_end_file_reason, Format, Mpv,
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
const PROP_PAUSED_FOR_CACHE: u64 = 7;

const DEFAULT_SW_WIDTH: u32 = 1280;
const DEFAULT_SW_HEIGHT: u32 = 720;
const MAX_SW_WIDTH: u32 = 1920;
const MAX_SW_HEIGHT: u32 = 1080;

fn map_mpv_err(err: libmpv2::Error) -> EngineError {
    EngineError::Backend(format!("libmpv2 error: {err:?}"))
}

/// Extracts `(video_url, audio_url)` from a BlitzPlay length-prefixed EDL URI
/// (`edl://%<vlen>%<video_url>;!new_stream;%<alen>%<audio_url>`).
fn split_edl_av_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("edl://%")?;
    let (vlen_str, after_vlen) = rest.split_once('%')?;
    let vlen: usize = vlen_str.parse().ok()?;
    if after_vlen.len() < vlen {
        return None;
    }
    let video_url = &after_vlen[..vlen];
    let after_video = after_vlen[vlen..].strip_prefix(";!new_stream;%")?;
    let (alen_str, after_alen) = after_video.split_once('%')?;
    let alen: usize = alen_str.parse().ok()?;
    if after_alen.len() < alen {
        return None;
    }
    let audio_url = &after_alen[..alen];
    if video_url.is_empty() || audio_url.is_empty() {
        return None;
    }
    Some((video_url.to_string(), audio_url.to_string()))
}

fn query_render_dimensions(mpv: &Mpv) -> (u32, u32) {
    let raw_w = mpv
        .get_property::<i64>("video-params/w")
        .or_else(|_| mpv.get_property::<i64>("dwidth"))
        .ok()
        .filter(|&v| v > 0)
        .map(|v| v as u32)
        .unwrap_or(DEFAULT_SW_WIDTH);
    let raw_h = mpv
        .get_property::<i64>("video-params/h")
        .or_else(|_| mpv.get_property::<i64>("dheight"))
        .ok()
        .filter(|&v| v > 0)
        .map(|v| v as u32)
        .unwrap_or(DEFAULT_SW_HEIGHT);

    // Preserve aspect ratio while capping software render resolution to 1080p
    // so 4K/8K 400Mbps HEVC stays smooth and responsive on CPU frame blits.
    if raw_w <= MAX_SW_WIDTH && raw_h <= MAX_SW_HEIGHT {
        return (raw_w.max(1), raw_h.max(1));
    }
    let scale_w = f64::from(MAX_SW_WIDTH) / f64::from(raw_w);
    let scale_h = f64::from(MAX_SW_HEIGHT) / f64::from(raw_h);
    let scale = scale_w.min(scale_h);
    let w = ((f64::from(raw_w) * scale).round() as u32).clamp(2, MAX_SW_WIDTH) & !1;
    let h = ((f64::from(raw_h) * scale).round() as u32).clamp(2, MAX_SW_HEIGHT) & !1;
    (w.max(2), h.max(2))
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
    pending_audio_url: Option<String>,
    pending_seek_secs: Option<f64>,
}

impl MpvBackend {
    pub fn new(config: MpvConfig) -> EngineResult<Self> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("vo", config.vo.as_str())?;
            init.set_option("hwdec", config.hwdec.as_mpv_str())?;
            init.set_option("ytdl", if config.ytdl { "yes" } else { "no" })?;
            init.set_option("sub-font", config.sub_font.as_str())?;
            init.set_option("sub-ass-shaper", config.sub_ass_shaper.as_str())?;

            // Explicit audio setup so Windows/macOS/Linux always output sound reliably.
            let _ = init.set_option("audio", "auto");
            let _ = init.set_option("aid", "auto");
            let _ = init.set_option("mute", "no");
            let _ = init.set_option("volume", "100");
            let _ = init.set_option("volume-max", "200");
            let _ = init.set_option("audio-client-name", "BlitzPlay");
            #[cfg(target_os = "windows")]
            let _ = init.set_option("ao", "wasapi,winmm,openal,sdl");
            #[cfg(target_os = "macos")]
            let _ = init.set_option("ao", "coreaudio,avfoundation,sdl");
            #[cfg(all(unix, not(target_os = "macos")))]
            let _ = init.set_option("ao", "pipewire,pulse,alsa,sdl");

            // Network resilience for YouTube / HTTPS direct streams on bundled libmpv builds.
            let _ = init.set_option("tls-verify", "no");
            let _ = init.set_option("force-seekable", "yes");
            let _ = init.set_option(
                "stream-lavf-o",
                "reconnect=1,reconnect_streamed=1,reconnect_delay_max=5",
            );
            let _ = init.set_option(
                "user-agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            );

            // Ultra-fast seeking & high-bitrate 4K/400Mbps HEVC + network stream tuning.
            let _ = init.set_option("keep-open", "yes");
            let _ = init.set_option("hr-seek", "no");
            let _ = init.set_option("vd-lavc-threads", "0");
            let _ = init.set_option("vd-lavc-fast", "yes");
            let _ = init.set_option("sws-scaler", "fast-bilinear");
            let _ = init.set_option("cache", "yes");
            let max_mib = config.demuxer_max_bytes_mib.max(256);
            init.set_option("demuxer-max-bytes", format!("{max_mib}MiB"))?;
            let _ = init.set_option("demuxer-max-back-bytes", "128MiB");
            let _ = init.set_option("demuxer-readahead-secs", "30");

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
        let _ = mpv.observe_property("paused-for-cache", Format::Flag, PROP_PAUSED_FOR_CACHE);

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
            pending_audio_url: None,
            pending_seek_secs: None,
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

        // Split adaptive YouTube DASH video+audio EDL URIs and attach the external
        // audio stream via `audio-add` upon `Event::FileLoaded` (never via `audio-files`,
        // which is a path-list property that splits URLs on `:` and `;`).
        self.pending_audio_url = None;
        self.pending_seek_secs = None;
        let _ = self.mpv.set_property("aid", "auto");
        if let Some((video_url, audio_url)) = split_edl_av_uri(&uri) {
            self.pending_audio_url = Some(audio_url);
            self.mpv
                .command("loadfile", &[video_url.as_str(), "replace"])
                .map_err(map_mpv_err)?;
        } else {
            self.mpv
                .command("loadfile", &[uri.as_str(), "replace"])
                .map_err(map_mpv_err)?;
        }

        self.state.source = Some(source);
        self.state.status = PlaybackStatus::Loading;
        self.state.position_secs = 0.0;
        self.state.duration_secs = 0.0;
        Ok(())
    }

    fn play(&mut self) -> EngineResult<()> {
        self.mpv.set_property("pause", false).map_err(map_mpv_err)?;
        if !matches!(
            self.state.status,
            PlaybackStatus::Loading | PlaybackStatus::Buffering
        ) {
            self.state.status = PlaybackStatus::Playing;
        }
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
        self.pending_audio_url = None;
        self.pending_seek_secs = None;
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
        if self.state.duration_secs <= 0.5 {
            if let Ok(dur) = self.mpv.get_property::<f64>("duration") {
                if dur.is_finite() && dur > 0.5 {
                    self.state.duration_secs = dur;
                }
            }
        }
        let clamped = if self.state.duration_secs > 0.5 {
            seconds.clamp(0.0, (self.state.duration_secs - 0.25).max(0.0))
        } else {
            seconds.max(0.0)
        };
        if self.state.source.is_none() || self.state.status == PlaybackStatus::Idle {
            self.state.position_secs = clamped;
            return Ok(());
        }
        if self.state.status == PlaybackStatus::Loading {
            self.pending_seek_secs = Some(clamped);
            self.state.position_secs = clamped;
            return Ok(());
        }
        let target = format!("{clamped:.3}");
        match self
            .mpv
            .command("seek", &[target.as_str(), "absolute+keyframes"])
        {
            Ok(()) => {
                self.pending_seek_secs = None;
                self.state.position_secs = clamped;
                Ok(())
            }
            Err(libmpv2::Error::Raw(-9)) => {
                // MPV_ERROR_COMMAND (-9) happens transiently when seeking while a stream
                // is still opening, unseekable, or rapidly scrubbed. Queue the seek for
                // FileLoaded and fall back to setting `time-pos` without surfacing an error.
                self.pending_seek_secs = Some(clamped);
                let _ = self.mpv.set_property("time-pos", clamped);
                self.state.position_secs = clamped;
                Ok(())
            }
            Err(err) => Err(map_mpv_err(err)),
        }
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
                Ok(Event::FileLoaded) => {
                    if let Some(audio_url) = self.pending_audio_url.take() {
                        let _ = self
                            .mpv
                            .command("audio-add", &[audio_url.as_str(), "select"]);
                        let _ = self.mpv.set_property("aid", "auto");
                    }
                    if let Ok(dur) = self.mpv.get_property::<f64>("duration") {
                        if dur.is_finite() && dur > 0.0 {
                            self.state.duration_secs = dur;
                            out.push(PlayerEvent::PositionUpdated {
                                position_secs: self.state.position_secs,
                                duration_secs: dur,
                            });
                        }
                    }
                    if let Some(seek_to) = self.pending_seek_secs.take() {
                        let safe_seek = if self.state.duration_secs > 0.5 {
                            seek_to.clamp(0.0, (self.state.duration_secs - 0.25).max(0.0))
                        } else {
                            seek_to.max(0.0)
                        };
                        let target = format!("{safe_seek:.3}");
                        let _ = self
                            .mpv
                            .command("seek", &[target.as_str(), "absolute+keyframes"]);
                        self.state.position_secs = safe_seek;
                    }
                    let paused = self.mpv.get_property::<bool>("pause").unwrap_or(false);
                    let buffering = self
                        .mpv
                        .get_property::<bool>("paused-for-cache")
                        .unwrap_or(false);
                    let status = if paused {
                        PlaybackStatus::Paused
                    } else if buffering {
                        PlaybackStatus::Buffering
                    } else {
                        PlaybackStatus::Playing
                    };
                    self.state.status = status;
                    out.push(PlayerEvent::StatusChanged(status));
                }
                Ok(Event::EndFile(reason)) => {
                    if reason == mpv_end_file_reason::Eof {
                        self.state.status = PlaybackStatus::Ended;
                        out.push(PlayerEvent::EndOfFile);
                    } else if reason == mpv_end_file_reason::Error {
                        self.pending_audio_url = None;
                        self.state.status = PlaybackStatus::Error;
                        out.push(PlayerEvent::StatusChanged(PlaybackStatus::Error));
                        out.push(PlayerEvent::Error(
                            "Stream failed to open or ended unexpectedly".into(),
                        ));
                    }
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
                        // Do not clear Loading before Event::FileLoaded confirms the stream opened.
                        if matches!(self.state.status, PlaybackStatus::Loading) && !paused {
                            continue;
                        }
                        let status = if paused {
                            PlaybackStatus::Paused
                        } else if matches!(self.state.status, PlaybackStatus::Buffering) {
                            PlaybackStatus::Buffering
                        } else {
                            PlaybackStatus::Playing
                        };
                        if status != self.state.status {
                            self.state.status = status;
                            out.push(PlayerEvent::StatusChanged(status));
                        }
                    }
                    (PROP_PAUSED_FOR_CACHE, PropertyData::Flag(buffering)) => {
                        let status = if buffering {
                            PlaybackStatus::Buffering
                        } else if self.state.status == PlaybackStatus::Buffering {
                            PlaybackStatus::Playing
                        } else {
                            self.state.status
                        };
                        if status != self.state.status {
                            self.state.status = status;
                            out.push(PlayerEvent::StatusChanged(status));
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_length_prefixed_youtube_edl_into_video_and_audio_urls() {
        let v = "https://rr1---sn.googlevideo.com/videoplayback?id=1&mime=video%2Fmp4;foo=bar";
        let a = "https://rr1---sn.googlevideo.com/videoplayback?id=1&mime=audio%2Fwebm;baz=1";
        let edl = format!("edl://%{}%{};!new_stream;%{}%{}", v.len(), v, a.len(), a);
        let (out_v, out_a) = split_edl_av_uri(&edl).expect("should split EDL URI");
        assert_eq!(out_v, v);
        assert_eq!(out_a, a);
    }
}

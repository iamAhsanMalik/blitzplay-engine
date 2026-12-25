use crate::error::{EngineError, EngineResult};
use crate::types::{
    AbLoop, AspectMode, EqConfig, MediaSource, PlaybackState, PlaybackStatus, PlayerEvent,
    SpatializerConfig, VideoEffectsConfig, VideoFrame,
};
use std::path::Path;

/// Decoupled media playback backend contract.
///
/// Implementations (`blitzplay-mpv`, future `blitzplay-alhazen`, or [`MockBackend`])
/// can be swapped freely without touching any Dioxus UI or compound components.
pub trait PlaybackBackend: Send {
    fn backend_name(&self) -> &'static str;

    fn load(&mut self, source: MediaSource) -> EngineResult<()>;
    fn play(&mut self) -> EngineResult<()>;
    fn pause(&mut self) -> EngineResult<()>;
    fn toggle_play(&mut self) -> EngineResult<()>;
    fn stop(&mut self) -> EngineResult<()>;

    fn seek(&mut self, seconds: f64) -> EngineResult<()>;
    fn set_volume(&mut self, volume_pct: f64) -> EngineResult<()>;
    fn set_muted(&mut self, muted: bool) -> EngineResult<()>;
    fn set_speed(&mut self, speed: f64) -> EngineResult<()>;
    fn set_aspect(&mut self, aspect: AspectMode) -> EngineResult<()>;

    fn set_ab_loop(&mut self, ab_loop: AbLoop) -> EngineResult<()>;
    fn select_audio_track(&mut self, track_id: Option<i64>) -> EngineResult<()>;
    fn select_subtitle_track(&mut self, track_id: Option<i64>) -> EngineResult<()>;
    fn add_subtitle_file(&mut self, path: &Path) -> EngineResult<()>;
    fn set_subtitle_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()>;
    fn set_audio_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()>;

    fn set_eq(&mut self, eq: EqConfig) -> EngineResult<()>;
    fn set_spatializer(&mut self, spatializer: SpatializerConfig) -> EngineResult<()>;
    fn set_video_effects(&mut self, effects: VideoEffectsConfig) -> EngineResult<()>;
    fn take_snapshot(&mut self, output_path: &Path) -> EngineResult<()>;

    /// Drain pending backend events since the previous poll.
    fn poll_events(&mut self) -> Vec<PlayerEvent>;

    /// Latest decoded RGBA frame for custom GPU renderers (e.g. Blitz `wgpu` surface).
    fn latest_frame(&self) -> Option<VideoFrame>;

    /// Returns a reactive snapshot of the backend's current state.
    fn state(&self) -> PlaybackState;
}

/// Deterministic in-memory backend for unit tests, headless SSR, and Web/WASM builds
/// when native C libraries (`libmpv`) are not linked.
#[derive(Debug, Default)]
pub struct MockBackend {
    state: PlaybackState,
    events: Vec<PlayerEvent>,
    frame: Option<VideoFrame>,
}

impl MockBackend {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_duration(mut self, duration_secs: f64) -> Self {
        self.state.duration_secs = duration_secs.max(0.0);
        self
    }

    pub fn push_test_frame(&mut self, frame: VideoFrame) {
        self.frame = Some(frame);
    }
}

impl PlaybackBackend for MockBackend {
    fn backend_name(&self) -> &'static str {
        "mock"
    }

    fn load(&mut self, source: MediaSource) -> EngineResult<()> {
        let uri = source.as_uri();
        if uri.trim().is_empty() {
            return Err(EngineError::InvalidSource("empty media source".into()));
        }
        let title = uri.rsplit(['/', '\\']).next().unwrap_or(&uri).to_string();
        self.state.source = Some(source);
        self.state.title = title.clone();
        self.state.position_secs = 0.0;
        if self.state.duration_secs <= 0.0 {
            self.state.duration_secs = 180.0;
        }
        self.state.status = PlaybackStatus::Playing;
        self.events.push(PlayerEvent::MediaTitleChanged(title));
        self.events
            .push(PlayerEvent::StatusChanged(PlaybackStatus::Playing));
        Ok(())
    }

    fn play(&mut self) -> EngineResult<()> {
        self.state.status = PlaybackStatus::Playing;
        self.events
            .push(PlayerEvent::StatusChanged(PlaybackStatus::Playing));
        Ok(())
    }

    fn pause(&mut self) -> EngineResult<()> {
        self.state.status = PlaybackStatus::Paused;
        self.events
            .push(PlayerEvent::StatusChanged(PlaybackStatus::Paused));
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
        self.state.status = PlaybackStatus::Idle;
        self.state.position_secs = 0.0;
        self.events
            .push(PlayerEvent::StatusChanged(PlaybackStatus::Idle));
        Ok(())
    }

    fn seek(&mut self, seconds: f64) -> EngineResult<()> {
        if !seconds.is_finite() {
            return Err(EngineError::InvalidParameter {
                name: "seconds",
                reason: "must be finite".into(),
            });
        }
        let clamped = if self.state.duration_secs > 0.0 {
            seconds.clamp(0.0, self.state.duration_secs)
        } else {
            seconds.max(0.0)
        };
        self.state.position_secs = clamped;
        self.events.push(PlayerEvent::PositionUpdated {
            position_secs: clamped,
            duration_secs: self.state.duration_secs,
        });
        Ok(())
    }

    fn set_volume(&mut self, volume_pct: f64) -> EngineResult<()> {
        if !volume_pct.is_finite() {
            return Err(EngineError::InvalidParameter {
                name: "volume_pct",
                reason: "must be finite".into(),
            });
        }
        self.state.volume_pct = volume_pct.clamp(0.0, 200.0);
        Ok(())
    }

    fn set_muted(&mut self, muted: bool) -> EngineResult<()> {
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
        self.state.speed = speed.clamp(0.25, 4.0);
        Ok(())
    }

    fn set_aspect(&mut self, aspect: AspectMode) -> EngineResult<()> {
        self.state.aspect = aspect;
        Ok(())
    }

    fn set_ab_loop(&mut self, ab_loop: AbLoop) -> EngineResult<()> {
        if let (Some(a), Some(b)) = (ab_loop.a_secs, ab_loop.b_secs) {
            if b <= a {
                return Err(EngineError::InvalidParameter {
                    name: "ab_loop",
                    reason: "loop B must be greater than loop A".into(),
                });
            }
        }
        self.state.ab_loop = ab_loop;
        Ok(())
    }

    fn select_audio_track(&mut self, _track_id: Option<i64>) -> EngineResult<()> {
        Ok(())
    }

    fn select_subtitle_track(&mut self, _track_id: Option<i64>) -> EngineResult<()> {
        Ok(())
    }

    fn add_subtitle_file(&mut self, path: &Path) -> EngineResult<()> {
        if path.as_os_str().is_empty() {
            return Err(EngineError::InvalidSource("empty subtitle path".into()));
        }
        Ok(())
    }

    fn set_subtitle_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()> {
        self.state.subtitle_delay_ms = delay_ms;
        Ok(())
    }

    fn set_audio_delay_ms(&mut self, delay_ms: i32) -> EngineResult<()> {
        self.state.audio_delay_ms = delay_ms;
        Ok(())
    }

    fn set_eq(&mut self, eq: EqConfig) -> EngineResult<()> {
        self.state.eq = eq.clamped();
        Ok(())
    }

    fn set_spatializer(&mut self, spatializer: SpatializerConfig) -> EngineResult<()> {
        self.state.spatializer = spatializer;
        Ok(())
    }

    fn set_video_effects(&mut self, effects: VideoEffectsConfig) -> EngineResult<()> {
        self.state.video_effects = effects;
        Ok(())
    }

    fn take_snapshot(&mut self, _output_path: &Path) -> EngineResult<()> {
        Ok(())
    }

    fn poll_events(&mut self) -> Vec<PlayerEvent> {
        std::mem::take(&mut self.events)
    }

    fn latest_frame(&self) -> Option<VideoFrame> {
        self.frame.clone()
    }

    fn state(&self) -> PlaybackState {
        self.state.clone()
    }
}

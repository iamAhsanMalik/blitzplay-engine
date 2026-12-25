use blitzplay_core::{
    AbLoop, AspectMode, EngineResult, EqConfig, MediaSource, PlaybackBackend, PlaybackQueue,
    PlaybackState, PlaybackStatus, QueueEntry, RepeatMode, SpatializerConfig, VideoEffectsConfig,
};
use blitzplay_dl::DownloadTask;
use dioxus::prelude::*;
use std::path::Path;

/// Reactive Dioxus handle exposed by `Player::Root` and consumed via [`use_player`].
#[derive(Clone, Copy)]
pub struct PlayerContext {
    backend: CopyValue<Box<dyn PlaybackBackend>>,
    pub state: Signal<PlaybackState>,
    pub queue: Signal<PlaybackQueue>,
    pub downloads: Signal<Vec<DownloadTask>>,
    pub last_error: Signal<Option<String>>,
}

impl PlayerContext {
    pub(crate) fn new(backend: Box<dyn PlaybackBackend>) -> Self {
        let initial_state = backend.state();
        Self {
            backend: CopyValue::new(backend),
            state: Signal::new(initial_state),
            queue: Signal::new(PlaybackQueue::new()),
            downloads: Signal::new(Vec::new()),
            last_error: Signal::new(None),
        }
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend.read().backend_name()
    }

    fn apply(&self, op: impl FnOnce(&mut dyn PlaybackBackend) -> EngineResult<()>) {
        let mut backend_cv = self.backend;
        let (res, snapshot) = {
            let mut b = backend_cv.write();
            let r = op(b.as_mut());
            let snap = b.state();
            (r, snap)
        };
        let mut state_sig = self.state;
        state_sig.set(snapshot);
        let mut err_sig = self.last_error;
        match res {
            Ok(()) => err_sig.set(None),
            Err(err) => err_sig.set(Some(err.to_string())),
        }
    }

    pub fn load(&self, source: MediaSource) {
        self.apply(|b| b.load(source));
    }

    pub fn play(&self) {
        self.apply(|b| b.play());
    }

    pub fn pause(&self) {
        self.apply(|b| b.pause());
    }

    pub fn toggle_play(&self) {
        self.apply(|b| b.toggle_play());
    }

    pub fn stop(&self) {
        self.apply(|b| b.stop());
    }

    pub fn seek(&self, seconds: f64) {
        self.apply(|b| b.seek(seconds));
    }

    pub fn set_volume(&self, volume_pct: f64) {
        self.apply(|b| b.set_volume(volume_pct));
    }

    pub fn toggle_mute(&self) {
        let next = !(self.state)().muted;
        self.apply(|b| b.set_muted(next));
    }

    pub fn set_speed(&self, speed: f64) {
        self.apply(|b| b.set_speed(speed));
    }

    pub fn set_aspect(&self, aspect: AspectMode) {
        self.apply(|b| b.set_aspect(aspect));
    }

    pub fn set_ab_loop(&self, ab_loop: AbLoop) {
        self.apply(|b| b.set_ab_loop(ab_loop));
    }

    pub fn select_audio_track(&self, track_id: Option<i64>) {
        self.apply(|b| b.select_audio_track(track_id));
    }

    pub fn select_subtitle_track(&self, track_id: Option<i64>) {
        self.apply(|b| b.select_subtitle_track(track_id));
    }

    pub fn add_subtitle_file(&self, path: &Path) {
        self.apply(|b| b.add_subtitle_file(path));
    }

    pub fn set_subtitle_delay_ms(&self, delay_ms: i32) {
        self.apply(|b| b.set_subtitle_delay_ms(delay_ms));
    }

    pub fn set_audio_delay_ms(&self, delay_ms: i32) {
        self.apply(|b| b.set_audio_delay_ms(delay_ms));
    }

    pub fn set_eq(&self, eq: EqConfig) {
        self.apply(|b| b.set_eq(eq));
    }

    pub fn set_spatializer(&self, spatializer: SpatializerConfig) {
        self.apply(|b| b.set_spatializer(spatializer));
    }

    pub fn set_video_effects(&self, effects: VideoEffectsConfig) {
        self.apply(|b| b.set_video_effects(effects));
    }

    pub fn enqueue(&self, entry: QueueEntry) {
        let mut q = self.queue;
        q.write().push(entry);
    }

    pub fn play_next(&self) {
        let mut q = self.queue;
        let next_source = q.write().next_entry().map(|e| e.source.clone());
        if let Some(src) = next_source {
            self.load(src);
        }
    }

    pub fn play_prev(&self) {
        let mut q = self.queue;
        let prev_source = q.write().prev_entry().map(|e| e.source.clone());
        if let Some(src) = prev_source {
            self.load(src);
        }
    }

    pub fn cycle_repeat(&self) {
        let mut q = self.queue;
        let next: RepeatMode = q.read().repeat.next();
        q.write().repeat = next;
        let mut state_sig = self.state;
        state_sig.write().repeat = next;
    }

    pub fn is_playing(&self) -> bool {
        (self.state)().status == PlaybackStatus::Playing
    }
}

/// Accesses the nearest ancestor `Player::Root` context.
pub fn use_player() -> PlayerContext {
    use_context::<PlayerContext>()
}

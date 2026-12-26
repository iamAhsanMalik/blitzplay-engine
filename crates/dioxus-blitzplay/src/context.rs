use blitzplay_core::{
    AbLoop, AspectMode, EngineResult, EqConfig, MediaSource, PlaybackBackend, PlaybackQueue,
    PlaybackState, PlaybackStatus, PlayerEvent, QueueEntry, RepeatMode, SpatializerConfig,
    VideoEffectsConfig,
};
use blitzplay_dl::{
    DownloadProgress, DownloadRequest, DownloadStatus, DownloadTask, RemoteMediaMetadata,
};
use blitzplay_mpv::SharedFrameBuffer;
use dioxus::prelude::*;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::path::Path;

/// Reactive Dioxus handle exposed by `Player::Root` and consumed via [`use_player`].
#[derive(Clone, Copy)]
pub struct PlayerContext {
    backend: CopyValue<Box<dyn PlaybackBackend>>,
    frame_buffer: CopyValue<SharedFrameBuffer>,
    pub state: Signal<PlaybackState>,
    pub queue: Signal<PlaybackQueue>,
    pub downloads: Signal<Vec<DownloadTask>>,
    pub metadata_preview: Signal<Option<RemoteMediaMetadata>>,
    pub is_fetching_metadata: Signal<bool>,
    pub last_error: Signal<Option<String>>,
    #[cfg(not(target_arch = "wasm32"))]
    download_cancels: CopyValue<HashMap<String, tokio::sync::watch::Sender<bool>>>,
    next_task_seq: CopyValue<u64>,
}

impl PlayerContext {
    pub(crate) fn new(backend: Box<dyn PlaybackBackend>, frame_buffer: SharedFrameBuffer) -> Self {
        let initial_state = backend.state();
        Self {
            backend: CopyValue::new(backend),
            frame_buffer: CopyValue::new(frame_buffer),
            state: Signal::new(initial_state),
            queue: Signal::new(PlaybackQueue::new()),
            downloads: Signal::new(Vec::new()),
            metadata_preview: Signal::new(None),
            is_fetching_metadata: Signal::new(false),
            last_error: Signal::new(None),
            #[cfg(not(target_arch = "wasm32"))]
            download_cancels: CopyValue::new(HashMap::new()),
            next_task_seq: CopyValue::new(1),
        }
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend.read().backend_name()
    }

    /// Returns a cloneable handle to the shared RGBA8 frame buffer for Blitz GPU rendering.
    pub fn frame_buffer(&self) -> SharedFrameBuffer {
        self.frame_buffer.read().clone()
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

    /// Non-blocking poll invoked by `Player::Root`'s event pump (60ms cadence on native).
    /// Uses `try_write()` in a tight scope so no borrow is ever held across `.await`.
    pub fn poll_events_and_sync(&self) {
        let mut backend_cv = self.backend;
        let polled = {
            let Ok(mut b) = backend_cv.try_write() else {
                return;
            };
            let events = b.poll_events();
            if events.is_empty() {
                return;
            }
            (events, b.state())
        };

        let (events, snapshot) = polled;
        let mut state_sig = self.state;
        state_sig.set(snapshot);

        let mut hit_eof = false;
        for ev in events {
            match ev {
                PlayerEvent::EndOfFile => hit_eof = true,
                PlayerEvent::Error(msg) => {
                    let mut err_sig = self.last_error;
                    err_sig.set(Some(msg));
                }
                _ => {}
            }
        }

        if hit_eof {
            self.advance_on_eof();
        }
    }

    /// Advances the queue on `EndOfFile` respecting `RepeatMode::One`, `All`, and `Off`.
    pub(crate) fn advance_on_eof(&self) {
        let mut q = self.queue;
        let repeat = q.peek().repeat;
        let next_source = match repeat {
            RepeatMode::One => q.peek().current().map(|e| e.source.clone()),
            RepeatMode::All | RepeatMode::Off => q.write().next_entry().map(|e| e.source.clone()),
        };

        if let Some(src) = next_source {
            self.load(src);
            self.play();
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

    fn alloc_task_id(&self) -> String {
        let mut seq_cv = self.next_task_seq;
        let id = {
            let mut seq = seq_cv.write();
            let current = *seq;
            *seq += 1;
            current
        };
        format!("dl-{id}")
    }

    /// Fetches remote media metadata (`yt-dlp --dump-single-json`) asynchronously
    /// and stores the result in [`Self::metadata_preview`].
    pub fn fetch_metadata(&self, url: String) {
        let trimmed = url.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let mut err_sig = self.last_error;
            err_sig.set(Some(
                "yt-dlp metadata fetch is unavailable on Web/WASM".into(),
            ));
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut fetching_sig = self.is_fetching_metadata;
            let mut preview_sig = self.metadata_preview;
            let mut err_sig = self.last_error;
            fetching_sig.set(true);
            err_sig.set(None);

            spawn(async move {
                let manager_res = resolve_or_provision_manager().await;
                let res = match manager_res {
                    Ok(mgr) => mgr.fetch_metadata(&trimmed, true).await,
                    Err(e) => Err(e),
                };
                match res {
                    Ok(meta) => {
                        preview_sig.set(Some(meta));
                        err_sig.set(None);
                    }
                    Err(err) => {
                        err_sig.set(Some(err.to_string()));
                    }
                }
                fetching_sig.set(false);
            });
        }
    }

    /// Starts an asynchronous download task, streaming live progress into [`Self::downloads`].
    pub fn start_download(&self, req: DownloadRequest) -> String {
        let task_id = self.alloc_task_id();
        let initial_title = req.url.clone();
        let task = DownloadTask {
            id: task_id.clone(),
            url: req.url.clone(),
            title: initial_title,
            quality: req.quality.clone(),
            status: DownloadStatus::FetchingMetadata,
            progress: DownloadProgress {
                phase: Some("Starting yt-dlp...".to_string()),
                ..DownloadProgress::default()
            },
            output_path: None,
            error: None,
        };

        let mut downloads_sig = self.downloads;
        downloads_sig.write().push(task);

        #[cfg(target_arch = "wasm32")]
        {
            if let Some(t) = downloads_sig.write().iter_mut().find(|t| t.id == task_id) {
                t.status = DownloadStatus::Failed;
                t.error = Some("yt-dlp downloads are unavailable on Web/WASM".into());
            }
            return task_id;
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
            let mut cancels_cv = self.download_cancels;
            cancels_cv.write().insert(task_id.clone(), cancel_tx);

            let (progress_tx, mut progress_rx) = tokio::sync::mpsc::channel::<DownloadProgress>(64);
            let id_for_progress = task_id.clone();
            let mut downloads_for_progress = self.downloads;

            spawn(async move {
                while let Some(prog) = progress_rx.recv().await {
                    let mut list = downloads_for_progress.write();
                    if let Some(item) = list.iter_mut().find(|t| t.id == id_for_progress) {
                        if let Some(ref title) = prog.title {
                            if !title.trim().is_empty() {
                                item.title = title.clone();
                            }
                        }
                        let is_phase_only = prog.downloaded_bytes == 0
                            && prog.total_bytes.is_none()
                            && prog.speed_bytes_per_sec.is_none();
                        if let Some(ref phase) = prog.phase {
                            let lower = phase.to_ascii_lowercase();
                            if lower.contains("merging")
                                || lower.contains("extracting")
                                || lower.contains("embedding")
                                || lower.contains("finalizing")
                            {
                                item.status = DownloadStatus::PostProcessing;
                            } else if lower.contains("fetching") {
                                item.status = DownloadStatus::FetchingMetadata;
                            } else if lower.contains("completed") {
                                item.status = DownloadStatus::Completed;
                            } else {
                                item.status = DownloadStatus::Downloading;
                            }
                            item.progress.phase = Some(phase.clone());
                        } else {
                            item.status = DownloadStatus::Downloading;
                        }
                        if !is_phase_only {
                            item.progress.percent = prog.percent;
                            if prog.downloaded_bytes > 0 {
                                item.progress.downloaded_bytes = prog.downloaded_bytes;
                            }
                            if prog.total_bytes.is_some() {
                                item.progress.total_bytes = prog.total_bytes;
                            }
                            item.progress.speed_bytes_per_sec = prog.speed_bytes_per_sec;
                            item.progress.eta_secs = prog.eta_secs;
                        } else if prog.percent > item.progress.percent {
                            item.progress.percent = prog.percent;
                        }
                    }
                }
            });

            let id_for_run = task_id.clone();
            let mut downloads_for_run = self.downloads;
            let mut cancels_for_run = self.download_cancels;
            let mut err_sig = self.last_error;

            spawn(async move {
                let manager_res = resolve_or_provision_manager().await;
                let run_res = match manager_res {
                    Ok(mgr) => {
                        {
                            let mut list = downloads_for_run.write();
                            if let Some(item) = list.iter_mut().find(|t| t.id == id_for_run) {
                                item.status = DownloadStatus::FetchingMetadata;
                                item.progress.phase = Some("Fetching stream info...".to_string());
                            }
                        }
                        mgr.download(&req, progress_tx, cancel_rx).await
                    }
                    Err(e) => Err(e),
                };

                cancels_for_run.write().remove(&id_for_run);

                let mut list = downloads_for_run.write();
                if let Some(item) = list.iter_mut().find(|t| t.id == id_for_run) {
                    match run_res {
                        Ok(path) => {
                            let disk_size = std::fs::metadata(&path)
                                .ok()
                                .map(|m| m.len())
                                .filter(|&n| n > 0);
                            if let Some(bytes) = disk_size {
                                item.progress.downloaded_bytes = bytes;
                                item.progress.total_bytes = Some(bytes);
                            } else if let Some(total) = item.progress.total_bytes {
                                if item.progress.downloaded_bytes == 0 {
                                    item.progress.downloaded_bytes = total;
                                }
                            }
                            item.status = DownloadStatus::Completed;
                            item.progress.percent = 100.0;
                            item.progress.phase = Some("Completed".to_string());
                            item.progress.speed_bytes_per_sec = None;
                            item.progress.eta_secs = Some(0);
                            if let Some(name) = path.file_stem().and_then(|s| s.to_str()) {
                                if !name.trim().is_empty() {
                                    item.title = name.to_string();
                                }
                            }
                            item.output_path = Some(path);
                            item.error = None;
                        }
                        Err(blitzplay_dl::DownloaderError::Cancelled) => {
                            item.status = DownloadStatus::Cancelled;
                            item.progress.phase = Some("Cancelled".to_string());
                        }
                        Err(err) => {
                            item.status = DownloadStatus::Failed;
                            item.progress.phase = Some("Failed".to_string());
                            item.error = Some(err.to_string());
                            err_sig.set(Some(err.to_string()));
                        }
                    }
                }
            });

            task_id
        }
    }

    /// Cancels an active download task by id.
    pub fn cancel_download(&self, task_id: &str) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut cancels_cv = self.download_cancels;
            let removed = cancels_cv.write().remove(task_id);
            if let Some(tx) = removed {
                let _ = tx.send(true);
            }
        }
        let mut downloads_sig = self.downloads;
        let mut list = downloads_sig.write();
        if let Some(item) = list.iter_mut().find(|t| t.id == task_id) {
            if matches!(
                item.status,
                DownloadStatus::Queued
                    | DownloadStatus::FetchingMetadata
                    | DownloadStatus::Downloading
                    | DownloadStatus::PostProcessing
            ) {
                item.status = DownloadStatus::Cancelled;
            }
        }
    }

    /// Removes a download task from [`Self::downloads`] (cancelling it first if active).
    pub fn remove_download(&self, task_id: &str) {
        self.cancel_download(task_id);
        let mut downloads_sig = self.downloads;
        downloads_sig.write().retain(|t| t.id != task_id);
    }

    /// Removes all finished (`Completed`, `Cancelled`, `Failed`) tasks from [`Self::downloads`].
    pub fn clear_completed_downloads(&self) {
        let mut downloads_sig = self.downloads;
        downloads_sig.write().retain(|t| {
            !matches!(
                t.status,
                DownloadStatus::Completed | DownloadStatus::Cancelled | DownloadStatus::Failed
            )
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn resolve_or_provision_manager(
) -> blitzplay_dl::DownloaderResult<blitzplay_dl::DownloadManager> {
    #[cfg(feature = "auto-provision")]
    {
        let bin = blitzplay_dl::ensure_ytdlp_binary().await?;
        let _ = blitzplay_dl::ensure_js_runtime(Some(&bin)).await;
        let ffmpeg = blitzplay_dl::resolve_ffmpeg_binary(Some(&bin));
        Ok(blitzplay_dl::DownloadManager::with_binaries(bin, ffmpeg))
    }
    #[cfg(not(feature = "auto-provision"))]
    {
        blitzplay_dl::DownloadManager::discover()
    }
}

/// Accesses the nearest ancestor `Player::Root` context.
pub fn use_player() -> PlayerContext {
    use_context::<PlayerContext>()
}

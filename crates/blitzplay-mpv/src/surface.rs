use blitzplay_core::VideoFrame;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// Lock-light shared RGBA8 frame mailbox between the playback thread and
/// Blitz Native's `blitz_dom::Widget::paint` (`wgpu::Texture`) renderer.
#[derive(Clone, Debug, Default)]
pub struct SharedFrameBuffer {
    inner: Arc<RwLock<Option<VideoFrame>>>,
    generation: Arc<AtomicU64>,
}

impl SharedFrameBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes a newly decoded frame for the UI surface.
    pub fn publish(&self, frame: VideoFrame) {
        let gen = frame.generation;
        if let Ok(mut guard) = self.inner.write() {
            *guard = Some(frame);
            self.generation.store(gen, Ordering::Release);
        }
    }

    /// Allocates the next monotonic generation id and publishes raw RGBA8 pixels.
    pub fn publish_rgba(&self, width: u32, height: u32, rgba: Vec<u8>, pts_ms: i64) -> u64 {
        let gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut guard) = self.inner.write() {
            *guard = Some(VideoFrame {
                width,
                height,
                rgba,
                pts_ms,
                generation: gen,
            });
        }
        gen
    }

    /// Fast lock-free check for whether a frame newer than `last_seen_gen` is available.
    pub fn has_newer(&self, last_seen_gen: u64) -> bool {
        self.generation.load(Ordering::Acquire) > last_seen_gen
    }

    /// Returns the latest generation number published so far (`0` when empty).
    pub fn latest_generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Returns the latest frame only if its generation is newer than `last_seen_gen`.
    pub fn take_if_newer(&self, last_seen_gen: u64) -> Option<VideoFrame> {
        if !self.has_newer(last_seen_gen) {
            return None;
        }
        let guard = self.inner.read().ok()?;
        let frame = guard.as_ref()?;
        if frame.generation > last_seen_gen {
            Some(frame.clone())
        } else {
            None
        }
    }

    /// Clones the latest frame unconditionally.
    pub fn latest(&self) -> Option<VideoFrame> {
        self.inner.read().ok().and_then(|g| g.clone())
    }

    /// Clears any buffered frame (e.g. on stop).
    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = None;
            self.generation.store(0, Ordering::Release);
        }
    }
}

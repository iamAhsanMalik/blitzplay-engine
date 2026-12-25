use blitzplay_core::VideoFrame;
use std::sync::{Arc, RwLock};

/// Lock-light shared RGBA8 frame mailbox between the playback thread and
/// Blitz Native's `blitz_dom::Widget::paint` (`wgpu::Texture`) renderer.
#[derive(Clone, Debug, Default)]
pub struct SharedFrameBuffer {
    inner: Arc<RwLock<Option<VideoFrame>>>,
}

impl SharedFrameBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Publishes a newly decoded frame for the UI surface.
    pub fn publish(&self, frame: VideoFrame) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = Some(frame);
        }
    }

    /// Returns the latest frame only if its generation is newer than `last_seen_gen`.
    pub fn take_if_newer(&self, last_seen_gen: u64) -> Option<VideoFrame> {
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
        }
    }
}

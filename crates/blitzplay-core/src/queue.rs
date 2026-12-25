use crate::types::{MediaSource, RepeatMode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub id: String,
    pub title: String,
    pub source: MediaSource,
}

/// Pure-Rust playback queue with repeat & navigation semantics.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackQueue {
    entries: Vec<QueueEntry>,
    current_index: Option<usize>,
    pub repeat: RepeatMode,
}

impl PlaybackQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[QueueEntry] {
        &self.entries
    }

    pub fn current_index(&self) -> Option<usize> {
        self.current_index
    }

    pub fn current(&self) -> Option<&QueueEntry> {
        self.current_index.and_then(|idx| self.entries.get(idx))
    }

    pub fn push(&mut self, entry: QueueEntry) {
        self.entries.push(entry);
        if self.current_index.is_none() {
            self.current_index = Some(0);
        }
    }

    pub fn remove(&mut self, index: usize) -> Option<QueueEntry> {
        if index >= self.entries.len() {
            return None;
        }
        let removed = self.entries.remove(index);
        self.current_index = match self.current_index {
            None => None,
            Some(_) if self.entries.is_empty() => None,
            Some(cur) if cur == index => Some(cur.min(self.entries.len() - 1)),
            Some(cur) if cur > index => Some(cur - 1),
            Some(cur) => Some(cur),
        };
        Some(removed)
    }

    pub fn select(&mut self, index: usize) -> Option<&QueueEntry> {
        if index < self.entries.len() {
            self.current_index = Some(index);
            self.entries.get(index)
        } else {
            None
        }
    }

    pub fn next_entry(&mut self) -> Option<&QueueEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let next = match (self.current_index, self.repeat) {
            (None, _) => Some(0),
            (Some(cur), RepeatMode::One) => Some(cur),
            (Some(cur), RepeatMode::All) => Some((cur + 1) % self.entries.len()),
            (Some(cur), RepeatMode::Off) if cur + 1 < self.entries.len() => Some(cur + 1),
            (Some(_), RepeatMode::Off) => None,
        };
        if let Some(idx) = next {
            self.current_index = Some(idx);
            self.entries.get(idx)
        } else {
            None
        }
    }

    pub fn prev_entry(&mut self) -> Option<&QueueEntry> {
        if self.entries.is_empty() {
            return None;
        }
        let prev = match (self.current_index, self.repeat) {
            (None, _) => Some(0),
            (Some(cur), RepeatMode::One) => Some(cur),
            (Some(0), RepeatMode::All) => Some(self.entries.len() - 1),
            (Some(0), RepeatMode::Off) => Some(0),
            (Some(cur), _) => Some(cur - 1),
        };
        if let Some(idx) = prev {
            self.current_index = Some(idx);
            self.entries.get(idx)
        } else {
            None
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.current_index = None;
    }
}

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Input media source accepted by any [`crate::PlaybackBackend`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaSource {
    LocalFile(PathBuf),
    Url(String),
}

impl MediaSource {
    /// Returns the string representation suitable for passing to playback backends.
    pub fn as_uri(&self) -> String {
        match self {
            Self::LocalFile(path) => path.to_string_lossy().into_owned(),
            Self::Url(url) => url.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackStatus {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Buffering,
    Ended,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    One,
    All,
}

impl RepeatMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectMode {
    #[default]
    Ratio16x9,
    Ratio21x9,
    Ratio4x3,
    Fill,
}

impl AspectMode {
    pub const fn as_mpv_override(self) -> &'static str {
        match self {
            Self::Ratio16x9 => "16:9",
            Self::Ratio21x9 => "21:9",
            Self::Ratio4x3 => "4:3",
            Self::Fill => "-1",
        }
    }

    pub const fn as_attr(self) -> &'static str {
        match self {
            Self::Ratio16x9 => "16:9",
            Self::Ratio21x9 => "21:9",
            Self::Ratio4x3 => "4:3",
            Self::Fill => "fill",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub id: i64,
    pub kind: TrackKind,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
    pub selected: bool,
    pub external: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub start_secs: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AbLoop {
    pub a_secs: Option<f64>,
    pub b_secs: Option<f64>,
}

/// Standard 10-band graphic equalizer center frequencies (Hz).
pub const EQ_FREQUENCIES_HZ: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    /// Preamp gain in dB (`-12.0..=12.0`).
    pub preamp_db: f64,
    /// 10 band gains in dB (`-12.0..=12.0`) aligned with [`EQ_FREQUENCIES_HZ`].
    pub bands_db: [f64; 10],
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands_db: [0.0; 10],
        }
    }
}

impl EqConfig {
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            preamp_db: self.preamp_db.clamp(-12.0, 12.0),
            bands_db: self.bands_db.map(|g| g.clamp(-12.0, 12.0)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpatializerConfig {
    pub enabled: bool,
    /// Room size `0.0..=1.0`.
    pub room_size: f64,
    /// Stereo width `0.0..=1.0`.
    pub width: f64,
    /// Wet mix `0.0..=1.0`.
    pub wet: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VideoEffectsConfig {
    /// Brightness `-100..=100` (0 default).
    pub brightness: i32,
    /// Contrast `-100..=100` (0 default).
    pub contrast: i32,
    /// Saturation `-100..=100` (0 default).
    pub saturation: i32,
    /// Gamma `-100..=100` (0 default).
    pub gamma: i32,
    /// Rotation in degrees (`0`, `90`, `180`, `270`).
    pub rotation_deg: u16,
}

/// Decoded RGBA8 video frame ready for GPU texture upload (e.g. Blitz `wgpu::Texture`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixel bytes (`width * height * 4`).
    pub rgba: Vec<u8>,
    /// Presentation timestamp in milliseconds.
    pub pts_ms: i64,
    /// Monotonically increasing frame counter so UI renderers skip redundant uploads.
    pub generation: u64,
}

/// Complete reactive snapshot of the active player state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlaybackState {
    pub status: PlaybackStatus,
    pub source: Option<MediaSource>,
    pub title: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume_pct: f64,
    pub muted: bool,
    pub speed: f64,
    pub aspect: AspectMode,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub ab_loop: AbLoop,
    pub subtitle_delay_ms: i32,
    pub audio_delay_ms: i32,
    pub tracks: Vec<TrackInfo>,
    pub chapters: Vec<Chapter>,
    pub eq: EqConfig,
    pub spatializer: SpatializerConfig,
    pub video_effects: VideoEffectsConfig,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Idle,
            source: None,
            title: String::new(),
            position_secs: 0.0,
            duration_secs: 0.0,
            volume_pct: 80.0,
            muted: false,
            speed: 1.0,
            aspect: AspectMode::default(),
            repeat: RepeatMode::default(),
            shuffle: false,
            ab_loop: AbLoop::default(),
            subtitle_delay_ms: 0,
            audio_delay_ms: 0,
            tracks: Vec::new(),
            chapters: Vec::new(),
            eq: EqConfig::default(),
            spatializer: SpatializerConfig::default(),
            video_effects: VideoEffectsConfig::default(),
        }
    }
}

/// Asynchronous events emitted by a [`crate::PlaybackBackend`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PlayerEvent {
    StatusChanged(PlaybackStatus),
    PositionUpdated {
        position_secs: f64,
        duration_secs: f64,
    },
    MediaTitleChanged(String),
    TracksChanged(Vec<TrackInfo>),
    ChaptersChanged(Vec<Chapter>),
    EndOfFile,
    Error(String),
}

/// Formats seconds into `MM:SS` or `HH:MM:SS`.
pub fn format_timestamp(seconds: f64) -> String {
    let total = seconds.max(0.0).floor() as u64;
    let hrs = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hrs > 0 {
        format!("{hrs:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

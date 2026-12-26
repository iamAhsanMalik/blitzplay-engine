use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DownloaderError {
    #[error("yt-dlp binary not found (checked BLITZPLAY_YTDLP_BIN, PATH, and app cache)")]
    BinaryNotFound,

    #[error("ffmpeg is required for {operation} but was not found on PATH")]
    FfmpegRequired { operation: &'static str },

    #[error("yt-dlp exited with status {code:?}: {stderr}")]
    ProcessFailed { code: Option<i32>, stderr: String },

    #[error("download was cancelled")]
    Cancelled,

    #[error("failed to parse yt-dlp output: {0}")]
    Parse(String),

    #[error("checksum mismatch: expected {expected}, got {actual}")]
    ChecksumMismatch { expected: String, actual: String },

    #[error("HTTP request failed: {0}")]
    Http(String),

    #[error("asset {0} not found in SHA2-256SUMS manifest")]
    ManifestMissingAsset(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type DownloaderResult<T> = Result<T, DownloaderError>;

/// High-level quality presets mapped to `yt-dlp` format selectors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadQuality {
    #[default]
    Best,
    P2160,
    P1080,
    P720,
    AudioMp3,
    AudioOpus,
    Custom(String),
}

impl DownloadQuality {
    pub fn as_key(&self) -> String {
        match self {
            Self::Best => "best".into(),
            Self::P2160 => "2160p".into(),
            Self::P1080 => "1080p".into(),
            Self::P720 => "720p".into(),
            Self::AudioMp3 => "audio-mp3".into(),
            Self::AudioOpus => "audio-opus".into(),
            Self::Custom(s) => format!("custom:{s}"),
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key {
            "2160p" => Self::P2160,
            "1080p" => Self::P1080,
            "720p" => Self::P720,
            "audio-mp3" => Self::AudioMp3,
            "audio-opus" => Self::AudioOpus,
            other if other.starts_with("custom:") => {
                Self::Custom(other.trim_start_matches("custom:").to_string())
            }
            _ => Self::Best,
        }
    }

    pub fn requires_ffmpeg(&self) -> bool {
        !matches!(self, Self::Custom(_))
    }

    pub fn yt_dlp_args(&self) -> Vec<String> {
        match self {
            Self::Best => vec![
                "-f".into(),
                "bv*+ba/b".into(),
                "--merge-output-format".into(),
                "mp4".into(),
            ],
            Self::P2160 => vec![
                "-f".into(),
                "bv*[height<=2160]+ba/b[height<=2160]/b".into(),
                "--merge-output-format".into(),
                "mp4".into(),
            ],
            Self::P1080 => vec![
                "-f".into(),
                "bv*[height<=1080]+ba/b[height<=1080]/b".into(),
                "--merge-output-format".into(),
                "mp4".into(),
            ],
            Self::P720 => vec![
                "-f".into(),
                "bv*[height<=720]+ba/b[height<=720]/b".into(),
                "--merge-output-format".into(),
                "mp4".into(),
            ],
            Self::AudioMp3 => vec![
                "-x".into(),
                "--audio-format".into(),
                "mp3".into(),
                "--audio-quality".into(),
                "0".into(),
            ],
            Self::AudioOpus => vec![
                "-x".into(),
                "--audio-format".into(),
                "opus".into(),
                "--audio-quality".into(),
                "0".into(),
            ],
            Self::Custom(selector) => vec!["-f".into(), selector.clone()],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub url: String,
    pub output_dir: PathBuf,
    pub quality: DownloadQuality,
    pub embed_subtitles: bool,
    pub embed_thumbnail: bool,
    pub subtitle_langs: Option<String>,
    /// When `true`, downloads all items in a playlist (`--yes-playlist`) into a playlist subfolder.
    #[serde(default)]
    pub allow_playlist: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FormatInfo {
    pub format_id: String,
    pub ext: String,
    pub resolution: Option<String>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub filesize_bytes: Option<u64>,
    pub fps: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RemoteMediaMetadata {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_secs: Option<f64>,
    pub thumbnail_url: Option<String>,
    pub webpage_url: Option<String>,
    pub is_playlist: bool,
    pub formats: Vec<FormatInfo>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    #[default]
    Queued,
    FetchingMetadata,
    Downloading,
    PostProcessing,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub percent: f64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub speed_bytes_per_sec: Option<f64>,
    pub eta_secs: Option<u64>,
    /// Human-readable processing phase (e.g. `"Fetching metadata..."`, `"Merging with ffmpeg..."`, `"Playlist 2/10"`).
    #[serde(default)]
    pub phase: Option<String>,
    /// Live resolved media title discovered during download.
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadTask {
    pub id: String,
    pub url: String,
    pub title: String,
    pub quality: DownloadQuality,
    pub status: DownloadStatus,
    pub progress: DownloadProgress,
    pub output_path: Option<PathBuf>,
    pub error: Option<String>,
}

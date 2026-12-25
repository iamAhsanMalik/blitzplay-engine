use serde::{Deserialize, Serialize};

/// Hardware decoding mode passed to libmpv (`hwdec`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum HwDecMode {
    #[default]
    AutoSafe,
    AutoCopy,
    Disabled,
    Custom(String),
}

impl HwDecMode {
    pub fn as_mpv_str(&self) -> &str {
        match self {
            Self::AutoSafe => "auto-safe",
            Self::AutoCopy => "auto-copy",
            Self::Disabled => "no",
            Self::Custom(val) => val.as_str(),
        }
    }
}

/// Configuration for initializing an `MpvBackend` instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvConfig {
    /// Video output driver (`"libmpv"` for custom Blitz `wgpu` surface rendering).
    pub vo: String,
    pub hwdec: HwDecMode,
    /// Enable mpv's built-in `ytdl_hook` so YouTube/Vimeo/Twitch URLs stream directly.
    pub ytdl: bool,
    /// Optional path to a managed `yt-dlp` binary (from `blitzplay-dl`).
    pub ytdl_path: Option<String>,
    /// Preferred subtitle font family (supports Arabic/Urdu RTL shaping via libass/HarfBuzz).
    pub sub_font: String,
    /// Enable RTL / complex script shaping in libass.
    pub sub_ass_shaper: String,
    /// Network demuxer cache size in MiB.
    pub demuxer_max_bytes_mib: u32,
}

impl Default for MpvConfig {
    fn default() -> Self {
        Self {
            vo: "libmpv".to_string(),
            hwdec: HwDecMode::AutoCopy,
            ytdl: true,
            ytdl_path: None,
            sub_font: "Noto Sans Arabic".to_string(),
            sub_ass_shaper: "complex".to_string(),
            demuxer_max_bytes_mib: 150,
        }
    }
}

use crate::types::{DownloaderError, DownloaderResult};
use std::path::{Path, PathBuf};

/// Environment variable override for an explicit `yt-dlp` binary path.
pub const YTDLP_BIN_ENV: &str = "BLITZPLAY_YTDLP_BIN";

/// Official standalone `yt-dlp/yt-dlp` release asset filename for the current OS & CPU arch.
pub fn platform_asset_name() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "yt-dlp_arm64.exe"
    }
    #[cfg(all(target_os = "windows", not(target_arch = "aarch64")))]
    {
        "yt-dlp.exe"
    }
    #[cfg(target_os = "macos")]
    {
        "yt-dlp_macos"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "yt-dlp_linux_aarch64"
    }
    #[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
    {
        "yt-dlp_linux"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        "yt-dlp"
    }
}

/// Official download URL for the latest standalone `yt-dlp` binary on this platform.
pub fn latest_release_download_url() -> String {
    format!(
        "https://github.com/yt-dlp/yt-dlp/releases/latest/download/{}",
        platform_asset_name()
    )
}

/// Official `SHA2-256SUMS` manifest URL for verifying downloaded binaries.
pub const LATEST_SHA256SUMS_URL: &str =
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS";

/// Default user-writable cache location for the managed `yt-dlp` binary.
pub fn managed_binary_path() -> Option<PathBuf> {
    let base = dirs::cache_dir()?;
    Some(
        base.join("blitzplay")
            .join("bin")
            .join(platform_asset_name()),
    )
}

/// Resolves `yt-dlp` in priority order:
/// 1. `BLITZPLAY_YTDLP_BIN` environment variable
/// 2. Managed binary under user cache directory (`~/.cache/blitzplay/bin/...`)
/// 3. `yt-dlp` / `yt-dlp.exe` on `PATH`
pub fn resolve_ytdlp_binary() -> DownloaderResult<PathBuf> {
    if let Ok(explicit) = std::env::var(YTDLP_BIN_ENV) {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
    }

    if let Some(managed) = managed_binary_path() {
        if managed.is_file() {
            return Ok(managed);
        }
    }

    if let Some(found) = find_on_path(if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    }) {
        return Ok(found);
    }

    Err(DownloaderError::BinaryNotFound)
}

/// Checks whether `ffmpeg` is available on `PATH` or alongside the `yt-dlp` binary.
pub fn resolve_ffmpeg_binary(ytdlp_path: Option<&Path>) -> Option<PathBuf> {
    let bin_name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(dir) = ytdlp_path.and_then(Path::parent) {
        let sibling = dir.join(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    find_on_path(bin_name)
}

fn find_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

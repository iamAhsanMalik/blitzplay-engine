use crate::parser::verify_sha256;
use crate::types::{DownloaderError, DownloaderResult};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;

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

/// Builds a unique sibling temp path in the same directory as `target_path` so
/// `tokio::fs::rename` is atomic on the same filesystem (no `EXDEV`).
pub(crate) fn sibling_temp_path(target_path: &Path) -> PathBuf {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let file_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("yt-dlp");
    target_path.with_file_name(format!(".{file_name}.tmp.{pid}.{nanos}"))
}

/// Verifies `bytes` against `expected_hex`, writes atomically via a sibling temp file,
/// sets `0o755` permissions on Unix before renaming, and cleans up on error.
pub async fn write_verified_binary_atomically(
    target_path: &Path,
    bytes: &[u8],
    expected_hex: &str,
) -> DownloaderResult<PathBuf> {
    verify_sha256(bytes, expected_hex)?;

    if let Some(parent) = target_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let tmp_path = sibling_temp_path(target_path);
    let write_res: DownloaderResult<()> = async {
        let mut file = tokio::fs::File::create(&tmp_path).await?;
        file.write_all(bytes).await?;
        file.flush().await?;
        drop(file);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o755);
            tokio::fs::set_permissions(&tmp_path, perms).await?;
        }

        tokio::fs::rename(&tmp_path, target_path).await?;
        Ok(())
    }
    .await;

    if let Err(err) = write_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(err);
    }

    Ok(target_path.to_path_buf())
}

/// Ensures a usable `yt-dlp` binary exists: returns any existing binary via
/// [`resolve_ytdlp_binary`], or downloads the official standalone release into
/// [`managed_binary_path`] with SHA-256 verification against `SHA2-256SUMS`.
#[cfg(feature = "auto-provision")]
pub async fn ensure_ytdlp_binary() -> DownloaderResult<PathBuf> {
    if let Ok(existing) = resolve_ytdlp_binary() {
        return Ok(existing);
    }

    let target_path = managed_binary_path().ok_or(DownloaderError::BinaryNotFound)?;
    let asset_name = platform_asset_name();
    let download_url = latest_release_download_url();
    ensure_ytdlp_binary_from(
        LATEST_SHA256SUMS_URL,
        &download_url,
        asset_name,
        &target_path,
    )
    .await
}

/// Downloads `download_url`, verifies it against `manifest_url` for `asset_name`,
/// and atomically installs it at `target_path`.
#[cfg(feature = "auto-provision")]
pub async fn ensure_ytdlp_binary_from(
    manifest_url: &str,
    download_url: &str,
    asset_name: &str,
    target_path: &Path,
) -> DownloaderResult<PathBuf> {
    use crate::parser::parse_sha256_manifest;
    use sha2::{Digest, Sha256};

    let client = reqwest::Client::builder()
        .user_agent(concat!("blitzplay-dl/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| DownloaderError::Http(e.to_string()))?;

    let manifest_text = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|e| DownloaderError::Http(e.to_string()))?
        .error_for_status()
        .map_err(|e| DownloaderError::Http(e.to_string()))?
        .text()
        .await
        .map_err(|e| DownloaderError::Http(e.to_string()))?;

    let expected_hex = parse_sha256_manifest(&manifest_text, asset_name)
        .ok_or_else(|| DownloaderError::ManifestMissingAsset(asset_name.to_string()))?;

    if let Some(parent) = target_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let tmp_path = sibling_temp_path(target_path);
    let stream_res: DownloaderResult<()> = async {
        let mut resp = client
            .get(download_url)
            .send()
            .await
            .map_err(|e| DownloaderError::Http(e.to_string()))?
            .error_for_status()
            .map_err(|e| DownloaderError::Http(e.to_string()))?;

        let mut file = tokio::fs::File::create(&tmp_path).await?;
        let mut hasher = Sha256::new();

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| DownloaderError::Http(e.to_string()))?
        {
            hasher.update(&chunk);
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);

        let actual_hex: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if actual_hex != expected_hex.to_ascii_lowercase() {
            return Err(DownloaderError::ChecksumMismatch {
                expected: expected_hex.to_ascii_lowercase(),
                actual: actual_hex,
            });
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o755);
            tokio::fs::set_permissions(&tmp_path, perms).await?;
        }

        tokio::fs::rename(&tmp_path, target_path).await?;
        Ok(())
    }
    .await;

    if let Err(err) = stream_res {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(err);
    }

    Ok(target_path.to_path_buf())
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

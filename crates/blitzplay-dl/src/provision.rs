use crate::parser::verify_sha256;
use crate::types::{DownloaderError, DownloaderResult};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;

/// Environment variable override for an explicit `yt-dlp` binary path.
pub const YTDLP_BIN_ENV: &str = "BLITZPLAY_YTDLP_BIN";

/// A detected JavaScript runtime supported by `yt-dlp`'s EJS YouTube solver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsRuntime {
    /// Runtime identifier accepted by `yt-dlp --js-runtimes` (`"deno"`, `"node"`, `"quickjs"`, `"bun"`).
    pub kind: &'static str,
    /// Full path to the runtime executable.
    pub path: PathBuf,
}

impl JsRuntime {
    /// Formats the `<kind>:<path>` argument value for `yt-dlp --js-runtimes`.
    pub fn ytdlp_spec(&self) -> String {
        format!("{}:{}", self.kind, self.path.display())
    }
}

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

/// Official standalone `quickjs-ng/quickjs` release asset filename (~2 MB) for the current platform.
pub fn quickjs_platform_asset_name() -> Option<&'static str> {
    #[cfg(target_os = "windows")]
    {
        Some("qjs-windows-x86_64.exe")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("qjs-darwin-arm64")
    }
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    {
        Some("qjs-darwin-x86_64")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Some("qjs-linux-aarch64")
    }
    #[cfg(all(target_os = "linux", not(target_arch = "aarch64")))]
    {
        Some("qjs-linux-x86_64")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

/// Official download URL for the latest standalone `quickjs-ng` binary on this platform.
pub fn latest_quickjs_download_url() -> Option<String> {
    quickjs_platform_asset_name().map(|asset| {
        format!("https://github.com/quickjs-ng/quickjs/releases/latest/download/{asset}")
    })
}

/// Default user-writable cache location for the managed `yt-dlp` binary.
pub fn managed_binary_path() -> Option<PathBuf> {
    let base = dirs::cache_dir()?;
    Some(
        base.join("blitzplay")
            .join("bin")
            .join(platform_asset_name()),
    )
}

/// Default user-writable cache location for the managed `qjs` (QuickJS-NG) binary.
pub fn managed_quickjs_path() -> Option<PathBuf> {
    let base = dirs::cache_dir()?;
    let name = if cfg!(windows) { "qjs.exe" } else { "qjs" };
    Some(base.join("blitzplay").join("bin").join(name))
}

fn current_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Resolves `yt-dlp` in priority order:
/// 1. `BLITZPLAY_YTDLP_BIN` environment variable
/// 2. Bundled binary next to the current executable (`blitzplay.exe` directory)
/// 3. Managed binary under user cache directory (`~/.cache/blitzplay/bin/...`)
/// 4. `yt-dlp` / `yt-dlp.exe` on `PATH`
pub fn resolve_ytdlp_binary() -> DownloaderResult<PathBuf> {
    if let Ok(explicit) = std::env::var(YTDLP_BIN_ENV) {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Ok(p);
        }
    }

    let default_name = if cfg!(windows) {
        "yt-dlp.exe"
    } else {
        "yt-dlp"
    };
    if let Some(exe_dir) = current_exe_dir() {
        for name in [platform_asset_name(), default_name] {
            let bundled = exe_dir.join(name);
            if bundled.is_file() {
                return Ok(bundled);
            }
        }
    }

    if let Some(managed) = managed_binary_path() {
        if managed.is_file() {
            return Ok(managed);
        }
    }

    if let Some(found) = find_on_path(default_name) {
        return Ok(found);
    }

    Err(DownloaderError::BinaryNotFound)
}

/// Checks whether `ffmpeg` is available alongside `yt-dlp`, next to the current executable, or on `PATH`.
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
    if let Some(exe_dir) = current_exe_dir() {
        let bundled = exe_dir.join(bin_name);
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    find_on_path(bin_name)
}

/// Discovers installed JavaScript runtimes supported by `yt-dlp` EJS (`deno`, `node`, `quickjs`,
/// `bun`), checking alongside `yt-dlp`, the managed BlitzPlay cache dir, `PATH`, and common
/// OS-specific installation directories.
pub fn resolve_js_runtimes(ytdlp_path: Option<&Path>) -> Vec<JsRuntime> {
    let specs: &[(&str, &str)] = if cfg!(windows) {
        &[
            ("deno", "deno.exe"),
            ("node", "node.exe"),
            ("quickjs", "qjs.exe"),
            ("bun", "bun.exe"),
        ]
    } else {
        &[
            ("deno", "deno"),
            ("node", "node"),
            ("quickjs", "qjs"),
            ("bun", "bun"),
        ]
    };

    let mut found = Vec::new();
    let ytdlp_dir = ytdlp_path.and_then(Path::parent);
    let exe_dir = current_exe_dir();
    let managed_dir = managed_binary_path().and_then(|p| p.parent().map(Path::to_path_buf));

    for &(kind, bin_name) in specs {
        let mut candidate: Option<PathBuf> = None;

        if let Some(dir) = ytdlp_dir {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                candidate = Some(sibling);
            }
        }
        if candidate.is_none() {
            if let Some(ref dir) = exe_dir {
                let bundled = dir.join(bin_name);
                if bundled.is_file() {
                    candidate = Some(bundled);
                }
            }
        }
        if candidate.is_none() {
            if let Some(ref dir) = managed_dir {
                let managed = dir.join(bin_name);
                if managed.is_file() {
                    candidate = Some(managed);
                }
            }
        }
        if candidate.is_none() {
            candidate = find_on_path(bin_name);
        }
        if candidate.is_none() {
            candidate = find_js_runtime_in_common_dirs(kind, bin_name);
        }

        if let Some(path) = candidate {
            found.push(JsRuntime { kind, path });
        }
    }

    found
}

/// Builds `--js-runtimes <kind>:<path>` CLI arguments for all detected JS runtimes.
pub fn ytdlp_js_runtime_args(ytdlp_path: Option<&Path>) -> Vec<String> {
    let mut args = Vec::new();
    for rt in resolve_js_runtimes(ytdlp_path) {
        args.push("--js-runtimes".to_string());
        args.push(rt.ytdlp_spec());
    }
    args
}

fn find_js_runtime_in_common_dirs(kind: &str, bin_name: &str) -> Option<PathBuf> {
    let mut dirs_to_check: Vec<PathBuf> = Vec::new();

    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        match kind {
            "deno" => dirs_to_check.push(home.join(".deno").join("bin")),
            "bun" => dirs_to_check.push(home.join(".bun").join("bin")),
            "node" => {
                dirs_to_check.push(home.join(".volta").join("bin"));
                dirs_to_check.push(home.join(".local").join("bin"));
            }
            "quickjs" => {
                dirs_to_check.push(home.join(".local").join("bin"));
            }
            _ => {}
        }
    }

    #[cfg(windows)]
    {
        if kind == "node" {
            dirs_to_check.push(PathBuf::from(r"C:\Program Files\nodejs"));
            if let Some(local_app) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
                dirs_to_check.push(local_app.join("Programs").join("nodejs"));
            }
        }
    }

    #[cfg(not(windows))]
    {
        dirs_to_check.push(PathBuf::from("/opt/homebrew/bin"));
        dirs_to_check.push(PathBuf::from("/usr/local/bin"));
    }

    for dir in dirs_to_check {
        let candidate = dir.join(bin_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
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

/// Ensures at least one JS runtime is available for `yt-dlp`'s YouTube EJS solver:
/// returns an already-installed runtime if found, otherwise downloads the lightweight
/// official `quickjs-ng` binary (~2 MB) into the managed BlitzPlay cache directory.
#[cfg(feature = "auto-provision")]
pub async fn ensure_js_runtime(ytdlp_path: Option<&Path>) -> DownloaderResult<JsRuntime> {
    if let Some(existing) = resolve_js_runtimes(ytdlp_path).into_iter().next() {
        return Ok(existing);
    }
    ensure_managed_quickjs_binary().await
}

/// Downloads the official `quickjs-ng` standalone binary (~2 MB) into [`managed_quickjs_path`]
/// if not already present, and returns it as a [`JsRuntime`].
#[cfg(feature = "auto-provision")]
pub async fn ensure_managed_quickjs_binary() -> DownloaderResult<JsRuntime> {
    let target_path = managed_quickjs_path().ok_or(DownloaderError::BinaryNotFound)?;
    if target_path.is_file() {
        return Ok(JsRuntime {
            kind: "quickjs",
            path: target_path,
        });
    }

    let download_url = latest_quickjs_download_url().ok_or(DownloaderError::BinaryNotFound)?;
    download_binary_atomically(&download_url, &target_path).await?;
    Ok(JsRuntime {
        kind: "quickjs",
        path: target_path,
    })
}

#[cfg(feature = "auto-provision")]
async fn download_binary_atomically(
    download_url: &str,
    target_path: &Path,
) -> DownloaderResult<PathBuf> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("blitzplay-dl/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| DownloaderError::Http(e.to_string()))?;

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
        let mut total_bytes: u64 = 0;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| DownloaderError::Http(e.to_string()))?
        {
            total_bytes += chunk.len() as u64;
            file.write_all(&chunk).await?;
        }
        file.flush().await?;
        drop(file);

        if total_bytes < 64 * 1024 {
            return Err(DownloaderError::Http(format!(
                "downloaded binary too small ({total_bytes} bytes)"
            )));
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

use crate::types::{
    DownloadProgress, DownloaderError, DownloaderResult, FormatInfo, RemoteMediaMetadata,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Machine-parseable progress template prefix emitted by `yt-dlp --progress-template`.
pub const PROGRESS_JSON_PREFIX: &str = "BLITZPLAY_PROGRESS:";

/// Argument passed to `--progress-template` so yt-dlp emits clean JSON lines without ANSI codes.
pub const PROGRESS_TEMPLATE_ARG: &str = "download:BLITZPLAY_PROGRESS:%(progress)j";

#[derive(Debug, Deserialize)]
struct RawProgressJson {
    downloaded_bytes: Option<u64>,
    total_bytes: Option<u64>,
    total_bytes_estimate: Option<u64>,
    speed: Option<f64>,
    eta: Option<f64>,
}

/// Parses a single stdout line emitted via [`PROGRESS_TEMPLATE_ARG`].
pub fn parse_progress_line(line: &str) -> Option<DownloadProgress> {
    let payload = line.trim().strip_prefix(PROGRESS_JSON_PREFIX)?;
    let raw: RawProgressJson = serde_json::from_str(payload).ok()?;
    let downloaded = raw.downloaded_bytes.unwrap_or(0);
    let total = raw.total_bytes.or(raw.total_bytes_estimate);
    let percent = match total {
        Some(t) if t > 0 => ((downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0),
        _ => 0.0,
    };
    Some(DownloadProgress {
        percent,
        downloaded_bytes: downloaded,
        total_bytes: total,
        speed_bytes_per_sec: raw.speed.filter(|s| s.is_finite() && *s >= 0.0),
        eta_secs: raw
            .eta
            .filter(|e| e.is_finite() && *e >= 0.0)
            .map(|e| e.round() as u64),
    })
}

#[derive(Debug, Deserialize)]
struct RawFormat {
    format_id: Option<String>,
    ext: Option<String>,
    resolution: Option<String>,
    vcodec: Option<String>,
    acodec: Option<String>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    fps: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct RawMetadata {
    id: Option<String>,
    title: Option<String>,
    uploader: Option<String>,
    channel: Option<String>,
    duration: Option<f64>,
    thumbnail: Option<String>,
    webpage_url: Option<String>,
    #[serde(rename = "_type")]
    entry_type: Option<String>,
    #[serde(default)]
    formats: Vec<RawFormat>,
}

/// Parses JSON produced by `yt-dlp --dump-single-json --no-warnings`.
pub fn parse_metadata_json(json: &str) -> DownloaderResult<RemoteMediaMetadata> {
    let raw: RawMetadata =
        serde_json::from_str(json).map_err(|e| DownloaderError::Parse(e.to_string()))?;

    let formats = raw
        .formats
        .into_iter()
        .filter_map(|f| {
            let format_id = f.format_id?;
            Some(FormatInfo {
                format_id,
                ext: f.ext.unwrap_or_else(|| "unknown".into()),
                resolution: f.resolution,
                vcodec: f.vcodec.filter(|v| v != "none"),
                acodec: f.acodec.filter(|a| a != "none"),
                filesize_bytes: f.filesize.or(f.filesize_approx),
                fps: f.fps,
            })
        })
        .collect();

    Ok(RemoteMediaMetadata {
        id: raw.id.unwrap_or_else(|| "unknown".into()),
        title: raw.title.unwrap_or_else(|| "Untitled Media".into()),
        uploader: raw.uploader.or(raw.channel),
        duration_secs: raw.duration,
        thumbnail_url: raw.thumbnail,
        webpage_url: raw.webpage_url,
        is_playlist: raw.entry_type.as_deref() == Some("playlist"),
        formats,
    })
}

/// Extracts the expected lowercase hex SHA-256 digest for `asset_name` from `SHA2-256SUMS`.
pub fn parse_sha256_manifest(manifest: &str, asset_name: &str) -> Option<String> {
    for line in manifest.lines() {
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == asset_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Verifies `bytes` against an expected lowercase hex SHA-256 digest.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> DownloaderResult<()> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let expected = expected_hex.trim().to_ascii_lowercase();
    if actual != expected {
        return Err(DownloaderError::ChecksumMismatch { expected, actual });
    }
    Ok(())
}

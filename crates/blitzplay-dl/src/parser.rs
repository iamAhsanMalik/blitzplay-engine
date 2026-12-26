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
    status: Option<String>,
    filename: Option<String>,
}

fn title_from_filename(raw: &str) -> Option<String> {
    let base = raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())?;
    let stem = base.rsplit_once('.').map(|(s, _)| s).unwrap_or(base).trim();
    if stem.is_empty() {
        None
    } else {
        Some(stem.to_string())
    }
}

fn parse_human_size_bytes(token: &str) -> Option<u64> {
    let clean = token.trim().trim_start_matches('~');
    if clean.is_empty() {
        return None;
    }
    let split_idx = clean
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(clean.len());
    let num: f64 = clean[..split_idx].parse().ok()?;
    if !num.is_finite() || num < 0.0 {
        return None;
    }
    let unit = clean[split_idx..].trim().to_ascii_lowercase();
    let mult = match unit.as_str() {
        "" | "b" => 1.0,
        "kib" => 1024.0,
        "kb" => 1_000.0,
        "mib" => 1024.0 * 1024.0,
        "mb" => 1_000_000.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "gb" => 1_000_000_000.0,
        "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "tb" => 1_000_000_000_000.0,
        _ => return None,
    };
    Some((num * mult).round() as u64)
}

fn parse_eta_token(token: &str) -> Option<u64> {
    let parts: Vec<&str> = token.trim().split(':').collect();
    match parts.as_slice() {
        [m, s] => Some(m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?),
        [h, m, s] => Some(
            h.parse::<u64>().ok()? * 3600 + m.parse::<u64>().ok()? * 60 + s.parse::<u64>().ok()?,
        ),
        _ => None,
    }
}

/// Parses standard yt-dlp `[download]  45.2% of 123.45MiB at  12.34MiB/s ETA 00:10`
/// or `[download] 100% of 123.45MiB in 00:10` lines as a fallback when JSON progress isn't emitted.
fn parse_standard_download_line(trimmed: &str) -> Option<DownloadProgress> {
    let rest = trimmed.strip_prefix("[download]")?.trim();
    let pct_end = rest.find('%')?;
    let pct: f64 = rest[..pct_end].trim().parse().ok()?;
    if !pct.is_finite() {
        return None;
    }
    let percent = pct.clamp(0.0, 100.0);
    let after_pct = rest[pct_end + 1..].trim();
    let tokens: Vec<&str> = after_pct.split_whitespace().collect();

    let mut total_bytes = None;
    let mut speed_bytes_per_sec = None;
    let mut eta_secs = None;

    let mut i = 0;
    while i < tokens.len() {
        match tokens[i] {
            "of" => {
                if let Some(tok) = tokens.get(i + 1) {
                    total_bytes = parse_human_size_bytes(tok);
                }
            }
            "at" => {
                if let Some(tok) = tokens.get(i + 1) {
                    if let Some(rate_tok) = tok.strip_suffix("/s") {
                        speed_bytes_per_sec = parse_human_size_bytes(rate_tok).map(|b| b as f64);
                    }
                }
            }
            "ETA" => {
                if let Some(tok) = tokens.get(i + 1) {
                    eta_secs = parse_eta_token(tok);
                }
            }
            _ => {}
        }
        i += 1;
    }

    let downloaded_bytes = total_bytes
        .map(|t| ((t as f64) * (percent / 100.0)).round() as u64)
        .unwrap_or(0);

    Some(DownloadProgress {
        percent,
        downloaded_bytes,
        total_bytes,
        speed_bytes_per_sec,
        eta_secs,
        phase: Some(if percent >= 100.0 {
            "Finalizing stream...".to_string()
        } else {
            "Downloading (16 threads)".to_string()
        }),
        title: None,
    })
}

/// Parses a single stdout/stderr line emitted via [`PROGRESS_TEMPLATE_ARG`] or standard `[download]`.
pub fn parse_progress_line(line: &str) -> Option<DownloadProgress> {
    let trimmed = line.trim();
    if let Some(idx) = trimmed.find(PROGRESS_JSON_PREFIX) {
        let payload = trimmed[idx + PROGRESS_JSON_PREFIX.len()..].trim();
        let raw: RawProgressJson = serde_json::from_str(payload).ok()?;
        let total = raw.total_bytes.or(raw.total_bytes_estimate);
        let mut downloaded = raw.downloaded_bytes.unwrap_or(0);
        if downloaded == 0 && raw.status.as_deref() == Some("finished") {
            if let Some(t) = total {
                downloaded = t;
            }
        }
        let percent = match total {
            Some(t) if t > 0 => ((downloaded as f64 / t as f64) * 100.0).clamp(0.0, 100.0),
            _ if raw.status.as_deref() == Some("finished") => 100.0,
            _ => 0.0,
        };
        let phase = match raw.status.as_deref() {
            Some("finished") => Some("Finalizing stream...".to_string()),
            _ => Some("Downloading (16 threads)".to_string()),
        };
        let title = raw.filename.as_deref().and_then(title_from_filename);
        return Some(DownloadProgress {
            percent,
            downloaded_bytes: downloaded,
            total_bytes: total,
            speed_bytes_per_sec: raw.speed.filter(|s| s.is_finite() && *s >= 0.0),
            eta_secs: raw
                .eta
                .filter(|e| e.is_finite() && *e >= 0.0)
                .map(|e| e.round() as u64),
            phase,
            title,
        });
    }

    parse_standard_download_line(trimmed)
}

/// Extracts a destination file path from `[download] Destination: <path>` or
/// `[download] <path> has already been downloaded`.
pub fn parse_destination_path(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("[download] Destination:") {
        let p = rest.trim();
        if !p.is_empty() {
            return Some(p.to_string());
        }
    }
    if let Some(rest) = trimmed.strip_prefix("[download]") {
        let rest = rest.trim();
        if let Some(path_part) = rest.strip_suffix("has already been downloaded") {
            let p = path_part.trim();
            if !p.is_empty() {
                return Some(p.to_string());
            }
        }
    }
    None
}

/// Parses non-JSON yt-dlp status lines (playlist progress, merging, extracting, destination title).
pub fn parse_status_line(line: &str) -> Option<(Option<String>, Option<String>, bool)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("[download] Downloading item ") {
        return Some((Some(format!("Playlist item {rest}")), None, false));
    }
    if let Some(rest) = trimmed.strip_prefix("[download] Destination:") {
        let title = title_from_filename(rest);
        return Some((Some("Downloading (16 threads)".to_string()), title, false));
    }
    if let Some(rest) = trimmed.strip_prefix("[download]") {
        let rest = rest.trim();
        if let Some(path_part) = rest.strip_suffix("has already been downloaded") {
            let title = title_from_filename(path_part);
            return Some((Some("Already downloaded".to_string()), title, true));
        }
    }
    if trimmed.starts_with("[Merger]") {
        return Some((Some("Merging video & audio...".to_string()), None, true));
    }
    if trimmed.starts_with("[ExtractAudio]") {
        return Some((Some("Extracting audio...".to_string()), None, true));
    }
    if trimmed.starts_with("[EmbedThumbnail]") || trimmed.starts_with("[EmbedSubtitle]") {
        return Some((Some("Embedding metadata...".to_string()), None, true));
    }
    if trimmed.starts_with("[youtube]") || trimmed.starts_with("[info]") {
        return Some((Some("Fetching stream info...".to_string()), None, false));
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_download_progress_line_with_bytes() {
        let line = "[download]  45.2% of 100.00MiB at  12.50MiB/s ETA 00:08";
        let prog = parse_progress_line(line).expect("should parse standard download progress");
        assert!((prog.percent - 45.2).abs() < 0.01);
        assert_eq!(prog.total_bytes, Some(104_857_600));
        assert!(prog.downloaded_bytes > 47_000_000);
        assert_eq!(prog.eta_secs, Some(8));
        assert!(prog.speed_bytes_per_sec.unwrap_or(0.0) > 13_000_000.0);
    }

    #[test]
    fn parses_already_downloaded_status_and_path() {
        let line = "[download] /tmp/Video [abc].mkv has already been downloaded";
        assert_eq!(
            parse_destination_path(line).as_deref(),
            Some("/tmp/Video [abc].mkv")
        );
        let (phase, title, is_post) = parse_status_line(line).expect("should parse status");
        assert_eq!(phase.as_deref(), Some("Already downloaded"));
        assert_eq!(title.as_deref(), Some("Video [abc]"));
        assert!(is_post);
    }
}

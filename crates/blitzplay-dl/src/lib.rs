#[cfg(not(target_arch = "wasm32"))]
pub mod manager;
pub mod parser;
#[cfg(not(target_arch = "wasm32"))]
pub mod provision;
pub mod types;

#[cfg(not(target_arch = "wasm32"))]
pub use manager::DownloadManager;
pub use parser::{
    parse_metadata_json, parse_progress_line, parse_sha256_manifest, verify_sha256,
    PROGRESS_JSON_PREFIX, PROGRESS_TEMPLATE_ARG,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "auto-provision"))]
pub use provision::{ensure_ytdlp_binary, ensure_ytdlp_binary_from};
#[cfg(not(target_arch = "wasm32"))]
pub use provision::{
    latest_release_download_url, managed_binary_path, platform_asset_name, resolve_ffmpeg_binary,
    resolve_ytdlp_binary, write_verified_binary_atomically, LATEST_SHA256SUMS_URL, YTDLP_BIN_ENV,
};
pub use types::{
    DownloadProgress, DownloadQuality, DownloadRequest, DownloadStatus, DownloadTask,
    DownloaderError, DownloaderResult, FormatInfo, RemoteMediaMetadata,
};

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn parses_json_progress_lines_cleanly() {
        let line = r#"BLITZPLAY_PROGRESS:{"downloaded_bytes":5242880,"total_bytes":10485760,"speed":1048576.0,"eta":5.0}"#;
        let p = parse_progress_line(line).expect("should parse progress");
        assert!((p.percent - 50.0).abs() < 0.01);
        assert_eq!(p.downloaded_bytes, 5_242_880);
        assert_eq!(p.total_bytes, Some(10_485_760));
        assert_eq!(p.eta_secs, Some(5));

        assert!(parse_progress_line("[download] Destination: video.mp4").is_none());
    }

    #[test]
    fn parses_ytdlp_metadata_and_formats() {
        let json = r#"{
            "id": "abc123",
            "title": "BlitzPlay Demo 4K",
            "uploader": "Ahsan",
            "duration": 245.5,
            "thumbnail": "https://img.example/thumb.jpg",
            "formats": [
                {"format_id": "251", "ext": "webm", "vcodec": "none", "acodec": "opus", "filesize": 3200000},
                {"format_id": "313", "ext": "webm", "resolution": "3840x2160", "vcodec": "vp9", "acodec": "none", "fps": 60.0}
            ]
        }"#;
        let meta = parse_metadata_json(json).unwrap();
        assert_eq!(meta.id, "abc123");
        assert_eq!(meta.title, "BlitzPlay Demo 4K");
        assert!(!meta.is_playlist);
        assert_eq!(meta.formats.len(), 2);
        assert!(meta.formats[0].vcodec.is_none());
        assert_eq!(meta.formats[1].resolution.as_deref(), Some("3840x2160"));
    }

    #[test]
    fn parses_and_verifies_sha256_manifest() {
        let payload = b"blitzplay-yt-dlp-test";
        let digest: String = Sha256::digest(payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let manifest = format!(
            "0000000000000000000000000000000000000000000000000000000000000000  other.bin\n{digest}  yt-dlp_linux\n"
        );
        let found = parse_sha256_manifest(&manifest, "yt-dlp_linux").unwrap();
        assert_eq!(found, digest);
        assert!(verify_sha256(payload, &digest).is_ok());
        assert!(verify_sha256(
            payload,
            "0000000000000000000000000000000000000000000000000000000000000000"
        )
        .is_err());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn atomic_binary_installer_verifies_hash_and_sets_executable() {
        let payload = b"#!/bin/sh\necho blitzplay\n";
        let digest: String = Sha256::digest(payload)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();

        let dir = std::env::temp_dir().join(format!("blitzplay-dl-test-{}", std::process::id()));
        let target = dir.join("yt-dlp-test");

        // Mismatched hash must fail without leaving target behind
        let bad = write_verified_binary_atomically(&target, payload, &"0".repeat(64)).await;
        assert!(matches!(bad, Err(DownloaderError::ChecksumMismatch { .. })));
        assert!(!target.exists());

        // Matching hash installs atomically with executable permission on Unix
        let installed = write_verified_binary_atomically(&target, payload, &digest)
            .await
            .expect("verified write should succeed");
        assert_eq!(installed, target);
        assert_eq!(std::fs::read(&target).unwrap(), payload);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

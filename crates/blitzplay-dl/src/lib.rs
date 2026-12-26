#[cfg(not(target_arch = "wasm32"))]
pub mod manager;
pub mod parser;
#[cfg(not(target_arch = "wasm32"))]
pub mod provision;
pub mod types;

#[cfg(not(target_arch = "wasm32"))]
pub use manager::{DownloadManager, YOUTUBE_FALLBACK_EXTRACTOR_ARGS};
pub use parser::{
    parse_metadata_json, parse_progress_line, parse_sha256_manifest, verify_sha256,
    PROGRESS_JSON_PREFIX, PROGRESS_TEMPLATE_ARG,
};
#[cfg(all(not(target_arch = "wasm32"), feature = "auto-provision"))]
pub use provision::{
    ensure_js_runtime, ensure_managed_quickjs_binary, ensure_ytdlp_binary, ensure_ytdlp_binary_from,
};
#[cfg(not(target_arch = "wasm32"))]
pub use provision::{
    latest_quickjs_download_url, latest_release_download_url, managed_binary_path,
    managed_quickjs_path, platform_asset_name, quickjs_platform_asset_name, resolve_ffmpeg_binary,
    resolve_js_runtimes, resolve_ytdlp_binary, write_verified_binary_atomically,
    ytdlp_js_runtime_args, JsRuntime, LATEST_SHA256SUMS_URL, YTDLP_BIN_ENV,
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
    #[test]
    fn resolves_sibling_js_runtimes_and_formats_cli_args() {
        let dir = std::env::temp_dir().join(format!("blitzplay-jsrt-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let fake_ytdlp = dir.join(if cfg!(windows) {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        });
        let fake_qjs = dir.join(if cfg!(windows) { "qjs.exe" } else { "qjs" });
        std::fs::write(&fake_ytdlp, b"stub").unwrap();
        std::fs::write(&fake_qjs, b"stub").unwrap();

        let runtimes = resolve_js_runtimes(Some(&fake_ytdlp));
        assert!(
            runtimes
                .iter()
                .any(|rt| rt.kind == "quickjs" && rt.path == fake_qjs),
            "should detect sibling qjs runtime"
        );

        let args = ytdlp_js_runtime_args(Some(&fake_ytdlp));
        let expected_spec = format!("quickjs:{}", fake_qjs.display());
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--js-runtimes" && w[1] == expected_spec));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn download_retries_on_youtube_403_with_fallback_client() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("blitzplay-dl-403-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let fake_ytdlp = dir.join("yt-dlp");
        let fake_ffmpeg = dir.join("ffmpeg");
        let out_file = dir.join("test_video.mp4");
        let args_log = dir.join("invocations.log");

        std::fs::write(&fake_ffmpeg, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&fake_ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();

        let script = format!(
            r#"#!/bin/sh
echo "$*" >> "{}"
case "$*" in
  *"--extractor-args"*"web_safari"*)
    printf "0123456789abcdef" > "{}"
    echo "{}"
    exit 0
    ;;
  *)
    echo "ERROR: unable to download video data: HTTP Error 403: Forbidden" >&2
    exit 1
    ;;
esac
"#,
            args_log.display(),
            out_file.display(),
            out_file.display()
        );
        std::fs::write(&fake_ytdlp, script).unwrap();
        std::fs::set_permissions(&fake_ytdlp, std::fs::Permissions::from_mode(0o755)).unwrap();

        let mgr = DownloadManager::with_binaries(fake_ytdlp, Some(fake_ffmpeg));
        let (tx, mut rx) = tokio::sync::mpsc::channel(32);
        let (_cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

        let req = DownloadRequest {
            url: "https://www.youtube.com/watch?v=6sFDRgY88bQ".to_string(),
            output_dir: dir.clone(),
            quality: DownloadQuality::P2160,
            embed_subtitles: false,
            embed_thumbnail: false,
            subtitle_langs: None,
            allow_playlist: false,
        };

        let result = mgr
            .download(&req, tx, cancel_rx)
            .await
            .expect("retry with fallback client should succeed");
        assert_eq!(result, out_file);

        let log = std::fs::read_to_string(&args_log).unwrap();
        let invocations: Vec<&str> = log.lines().collect();
        assert_eq!(
            invocations.len(),
            2,
            "expected initial attempt + 1 fallback retry"
        );
        assert!(invocations[1].contains("--no-cache-dir"));
        assert!(invocations[1].contains("youtube:player_client=web_safari,web_embedded,default"));

        let mut saw_completed_size = false;
        while let Ok(ev) = rx.try_recv() {
            if ev.downloaded_bytes == 16 && ev.total_bytes == Some(16) {
                saw_completed_size = true;
            }
        }
        assert!(
            saw_completed_size,
            "should emit non-zero final file size after retry"
        );

        let _ = std::fs::remove_dir_all(&dir);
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

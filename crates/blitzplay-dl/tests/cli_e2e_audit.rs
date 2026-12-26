//! Real end-to-end CLI integration tests for `blitzplay-dl::DownloadManager`.
//!
//! Spawns actual OS subprocesses (`/usr/bin/ffmpeg` when available + executable mock `yt-dlp`
//! scripts) to verify:
//! 1. Normal JSON progress + `[Merger]` post-processing emits exact disk bytes (never `0 KB`).
//! 2. Already-downloaded files (`has already been downloaded`, zero JSON lines) still resolve
//!    the output path and emit exact disk bytes (`downloaded_bytes == total_bytes == disk_len`).
//! 3. Standard `[download] XX% of YY at ZZ/s ETA ...` fallback lines parse live bytes/speed/ETA
//!    and finish with exact disk bytes.

#![cfg(unix)]

use blitzplay_dl::{DownloadManager, DownloadQuality, DownloadRequest};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::sync::{mpsc, watch};

fn make_real_mkv_fixture(dest: &Path) -> u64 {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).expect("create fixture dir");
    }
    // Use real ffmpeg if installed in the environment to produce a genuine MKV with video+audio.
    let ffmpeg_ok = Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=orange:s=320x180:d=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(dest)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !ffmpeg_ok {
        // Fallback deterministic non-empty payload if ffmpeg is unavailable in minimal CI.
        fs::write(dest, vec![0x1A_u8; 65_536]).expect("write fallback fixture");
    }
    let bytes = fs::metadata(dest).expect("stat fixture").len();
    assert!(bytes > 1024, "fixture must be > 1 KB, got {bytes}");
    bytes
}

fn write_executable_script(path: &Path, script: &str) {
    fs::write(path, script).expect("write mock yt-dlp script");
    let mut perms = fs::metadata(path).expect("stat script").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod +x mock yt-dlp");
}

fn temp_audit_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "blitzplay_dl_audit_{}_{}",
        name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp audit dir");
    dir
}

#[tokio::test]
async fn cli_e2e_normal_json_progress_and_merger_emits_real_disk_size() {
    let dir = temp_audit_dir("normal_json");
    let out_file = dir.join("Burkina Faso 4K [tpPlIWItHlk].mkv");
    let expected_bytes = make_real_mkv_fixture(&out_file);

    let mock_ytdlp = dir.join("mock_ytdlp.sh");
    write_executable_script(
        &mock_ytdlp,
        &format!(
            r#"#!/bin/sh
echo '[youtube] tpPlIWItHlk: Downloading webpage'
echo 'BLITZPLAY_PROGRESS:{{"status":"downloading","downloaded_bytes":1048576,"total_bytes":4194304,"speed":2097152.0,"eta":2,"title":"Burkina Faso 4K"}}'
echo '[Merger] Merging formats into "{out}"'
echo '{out}'
"#,
            out = out_file.display()
        ),
    );

    let mgr = DownloadManager::with_binaries(mock_ytdlp, Some(PathBuf::from("/usr/bin/ffmpeg")));
    let (tx, mut rx) = mpsc::channel(32);
    let (_cancel_tx, cancel_rx) = watch::channel(false);

    let req = DownloadRequest {
        url: "https://www.youtube.com/watch?v=tpPlIWItHlk".to_string(),
        output_dir: dir.clone(),
        quality: DownloadQuality::P2160,
        embed_subtitles: false,
        subtitle_langs: None,
        embed_thumbnail: false,
        allow_playlist: false,
    };

    let resolved = mgr
        .download(&req, tx, cancel_rx)
        .await
        .expect("download should succeed");
    assert_eq!(resolved, out_file);

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    let last = events.last().expect("must emit final progress event");
    assert!((last.percent - 100.0).abs() < 0.01);
    assert_eq!(last.downloaded_bytes, expected_bytes);
    assert_eq!(last.total_bytes, Some(expected_bytes));
    assert_eq!(last.phase.as_deref(), Some("Completed"));

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cli_e2e_already_downloaded_file_never_reports_zero_kb() {
    let dir = temp_audit_dir("already_downloaded");
    let out_file = dir.join("How Burkina Faso Built So Much [tpPlIWItHlk].mkv");
    let expected_bytes = make_real_mkv_fixture(&out_file);

    // Simulates yt-dlp when file already exists on disk: NO JSON progress lines, NO --print line,
    // only `[download] <path> has already been downloaded`.
    let mock_ytdlp = dir.join("mock_ytdlp_existing.sh");
    write_executable_script(
        &mock_ytdlp,
        &format!(
            r#"#!/bin/sh
echo '[youtube] tpPlIWItHlk: Downloading webpage'
echo '[download] {out} has already been downloaded'
"#,
            out = out_file.display()
        ),
    );

    let mgr = DownloadManager::with_binaries(mock_ytdlp, Some(PathBuf::from("/usr/bin/ffmpeg")));
    let (tx, mut rx) = mpsc::channel(32);
    let (_cancel_tx, cancel_rx) = watch::channel(false);

    let req = DownloadRequest {
        url: "https://www.youtube.com/watch?v=tpPlIWItHlk".to_string(),
        output_dir: dir.clone(),
        quality: DownloadQuality::P2160,
        embed_subtitles: false,
        subtitle_langs: None,
        embed_thumbnail: false,
        allow_playlist: false,
    };

    let resolved = mgr
        .download(&req, tx, cancel_rx)
        .await
        .expect("already-downloaded file should succeed via destination fallback");
    assert_eq!(resolved, out_file);

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    let last = events.last().expect("must emit authoritative final size");
    assert_eq!(last.downloaded_bytes, expected_bytes);
    assert_eq!(last.total_bytes, Some(expected_bytes));
    assert!(
        last.downloaded_bytes > 0,
        "completed download must NEVER be 0 KB"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn cli_e2e_standard_ytdlp_fallback_progress_lines_and_final_disk_size() {
    let dir = temp_audit_dir("std_fallback");
    let out_file = dir.join("Standard Fallback Video.mkv");
    let expected_bytes = make_real_mkv_fixture(&out_file);

    let mock_ytdlp = dir.join("mock_ytdlp_std.sh");
    write_executable_script(
        &mock_ytdlp,
        &format!(
            r#"#!/bin/sh
echo '[download] Destination: {out}'
echo '[download]  45.2% of  100.00MiB at   12.50MiB/s ETA 00:08'
echo '[download] 100.0% of  100.00MiB in 00:08 at 12.50MiB/s'
echo '{out}'
"#,
            out = out_file.display()
        ),
    );

    let mgr = DownloadManager::with_binaries(mock_ytdlp, Some(PathBuf::from("/usr/bin/ffmpeg")));
    let (tx, mut rx) = mpsc::channel(32);
    let (_cancel_tx, cancel_rx) = watch::channel(false);

    let req = DownloadRequest {
        url: "https://www.youtube.com/watch?v=fallback123".to_string(),
        output_dir: dir.clone(),
        quality: DownloadQuality::P1080,
        embed_subtitles: false,
        subtitle_langs: None,
        embed_thumbnail: false,
        allow_playlist: false,
    };

    let resolved = mgr
        .download(&req, tx, cancel_rx)
        .await
        .expect("standard fallback download should succeed");
    assert_eq!(resolved, out_file);

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }
    assert!(
        events.iter().any(|e| (e.percent - 45.2).abs() < 0.1
            && e.eta_secs == Some(8)
            && e.downloaded_bytes > 40_000_000),
        "must parse standard [download] XX% of YY at ZZ/s ETA ... line"
    );
    let last = events.last().expect("must emit final disk size");
    assert_eq!(last.downloaded_bytes, expected_bytes);
    assert_eq!(last.total_bytes, Some(expected_bytes));

    let _ = fs::remove_dir_all(&dir);
}

use crate::parser::{
    parse_destination_path, parse_metadata_json, parse_progress_line, parse_status_line,
    PROGRESS_TEMPLATE_ARG,
};
use crate::provision::{resolve_ffmpeg_binary, resolve_ytdlp_binary};
use crate::types::{
    DownloadProgress, DownloadRequest, DownloaderError, DownloaderResult, RemoteMediaMetadata,
};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, watch};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn configure_command(binary: &Path) -> Command {
    let mut cmd = Command::new(binary);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Thin, async `yt-dlp` process manager with cancellation, playlist support,
/// 16-thread concurrent fragments, and real-time progress events.
#[derive(Clone, Debug)]
pub struct DownloadManager {
    ytdlp_path: PathBuf,
    ffmpeg_path: Option<PathBuf>,
}

impl DownloadManager {
    /// Auto-discovers `yt-dlp` and optional `ffmpeg` from env, managed cache, or `PATH`.
    pub fn discover() -> DownloaderResult<Self> {
        let ytdlp_path = resolve_ytdlp_binary()?;
        let ffmpeg_path = resolve_ffmpeg_binary(Some(&ytdlp_path));
        Ok(Self {
            ytdlp_path,
            ffmpeg_path,
        })
    }

    pub fn with_binaries(ytdlp_path: PathBuf, ffmpeg_path: Option<PathBuf>) -> Self {
        Self {
            ytdlp_path,
            ffmpeg_path,
        }
    }

    pub fn ytdlp_path(&self) -> &Path {
        &self.ytdlp_path
    }

    pub fn has_ffmpeg(&self) -> bool {
        self.ffmpeg_path.is_some()
    }

    /// Fetches full video or flat playlist metadata via `yt-dlp --dump-single-json`.
    pub async fn fetch_metadata(
        &self,
        url: &str,
        flat_playlist: bool,
    ) -> DownloaderResult<RemoteMediaMetadata> {
        let mut cmd = configure_command(&self.ytdlp_path);
        cmd.arg("--dump-single-json").arg("--no-warnings");
        if flat_playlist {
            cmd.arg("--flat-playlist");
        } else {
            cmd.arg("--no-playlist");
        }
        cmd.arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());

        let output = cmd.output().await?;
        if !output.status.success() {
            return Err(DownloaderError::ProcessFailed {
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_metadata_json(&stdout)
    }

    /// Runs a high-speed multi-threaded download with live [`DownloadProgress`] updates
    /// and cooperative cancellation.
    ///
    /// Returns the exact final path reported by `yt-dlp --print after_move:filepath`.
    pub async fn download(
        &self,
        request: &DownloadRequest,
        progress_tx: mpsc::Sender<DownloadProgress>,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> DownloaderResult<PathBuf> {
        if (request.quality.requires_ffmpeg() || request.embed_subtitles || request.embed_thumbnail)
            && !self.has_ffmpeg()
        {
            return Err(DownloaderError::FfmpegRequired {
                operation: "muxing, audio extraction, or embedding",
            });
        }

        tokio::fs::create_dir_all(&request.output_dir).await?;

        let _ = progress_tx
            .send(DownloadProgress {
                phase: Some("Fetching stream info...".to_string()),
                ..DownloadProgress::default()
            })
            .await;

        let mut cmd = configure_command(&self.ytdlp_path);
        // Note: `--print` implicitly enables `--quiet` in yt-dlp, so `--no-quiet` + `--progress`
        // are required so live progress templates & post-processing phases actually stream out.
        cmd.arg("--no-quiet")
            .arg("--progress")
            .arg("--newline")
            .arg("--no-colors")
            .arg("--no-simulate")
            .arg("--continue")
            .arg("--concurrent-fragments")
            .arg("16")
            .arg("--http-chunk-size")
            .arg("10M")
            .arg("--buffer-size")
            .arg("16K")
            .arg("--retries")
            .arg("10")
            .arg("--fragment-retries")
            .arg("10")
            .arg("--progress-template")
            .arg(PROGRESS_TEMPLATE_ARG)
            .arg("--print")
            .arg("after_move:filepath")
            .arg("-P")
            .arg(&request.output_dir);

        if request.allow_playlist {
            cmd.arg("--yes-playlist")
                .arg("-o")
                .arg("%(playlist_title,title)s/%(playlist_index)02d - %(title)s.%(ext)s");
        } else {
            cmd.arg("--no-playlist");
        }

        if let Some(ref ffmpeg) = self.ffmpeg_path {
            if let Some(dir) = ffmpeg.parent() {
                cmd.arg("--ffmpeg-location").arg(dir);
            }
        }

        for arg in request.quality.yt_dlp_args() {
            cmd.arg(arg);
        }

        if request.embed_subtitles {
            cmd.arg("--embed-subs");
            if let Some(ref langs) = request.subtitle_langs {
                cmd.arg("--sub-langs").arg(langs);
            }
        }
        if request.embed_thumbnail {
            cmd.arg("--embed-thumbnail");
        }

        cmd.arg(&request.url)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn()?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| DownloaderError::Parse("missing child stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| DownloaderError::Parse("missing child stderr".into()))?;

        let stderr_tx = progress_tx.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            let mut buf = String::new();
            let mut stderr_dest: Option<PathBuf> = None;
            while let Ok(Some(line)) = reader.next_line().await {
                if let Some(dest) = parse_destination_path(&line) {
                    stderr_dest = Some(PathBuf::from(dest));
                }
                if let Some(progress) = parse_progress_line(&line) {
                    let _ = stderr_tx.send(progress).await;
                    continue;
                }
                if let Some((phase, title, is_post)) = parse_status_line(&line) {
                    let _ = stderr_tx
                        .send(DownloadProgress {
                            percent: if is_post { 100.0 } else { 0.0 },
                            phase,
                            title,
                            ..DownloadProgress::default()
                        })
                        .await;
                }
                if !buf.is_empty() {
                    buf.push('\n');
                }
                buf.push_str(&line);
            }
            (buf, stderr_dest)
        });

        let mut lines = BufReader::new(stdout).lines();
        let mut final_path: Option<PathBuf> = None;
        let mut stdout_dest: Option<PathBuf> = None;

        loop {
            tokio::select! {
                _ = cancel_rx.changed(), if !*cancel_rx.borrow() => {
                    if *cancel_rx.borrow() {
                        let _ = child.kill().await;
                        return Err(DownloaderError::Cancelled);
                    }
                }
                line_res = lines.next_line() => {
                    match line_res? {
                        Some(line) => {
                            if let Some(dest) = parse_destination_path(&line) {
                                stdout_dest = Some(PathBuf::from(dest));
                            }
                            if let Some(progress) = parse_progress_line(&line) {
                                let _ = progress_tx.send(progress).await;
                            } else if let Some((phase, title, is_post)) = parse_status_line(&line) {
                                let _ = progress_tx
                                    .send(DownloadProgress {
                                        percent: if is_post { 100.0 } else { 0.0 },
                                        phase,
                                        title,
                                        ..DownloadProgress::default()
                                    })
                                    .await;
                            } else {
                                let trimmed = line.trim();
                                if !trimmed.is_empty() && !trimmed.starts_with('[') {
                                    final_path = Some(PathBuf::from(trimmed));
                                }
                            }
                        }
                        None => break,
                    }
                }
            }
        }

        let status = child.wait().await?;
        let (stderr_text, stderr_dest) = stderr_task.await.unwrap_or_default();
        if !status.success() {
            return Err(DownloaderError::ProcessFailed {
                code: status.code(),
                stderr: stderr_text,
            });
        }

        let resolved_path = final_path.or(stdout_dest).or(stderr_dest).ok_or_else(|| {
            DownloaderError::Parse("yt-dlp succeeded but did not print final filepath".into())
        })?;

        // Emit authoritative final file size from disk so completed downloads never display 0 KB.
        if let Ok(meta) = tokio::fs::metadata(&resolved_path).await {
            let file_bytes = meta.len();
            if file_bytes > 0 {
                let title = resolved_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(ToString::to_string);
                let _ = progress_tx
                    .send(DownloadProgress {
                        percent: 100.0,
                        downloaded_bytes: file_bytes,
                        total_bytes: Some(file_bytes),
                        speed_bytes_per_sec: None,
                        eta_secs: Some(0),
                        phase: Some("Completed".to_string()),
                        title,
                    })
                    .await;
            }
        }

        Ok(resolved_path)
    }

    /// Runs `yt-dlp -U` to self-update a standalone managed binary.
    pub async fn self_update(&self) -> DownloaderResult<String> {
        let mut cmd = configure_command(&self.ytdlp_path);
        cmd.arg("-U").stdout(Stdio::piped()).stderr(Stdio::piped());
        let output = cmd.output().await?;
        if !output.status.success() {
            return Err(DownloaderError::ProcessFailed {
                code: output.status.code(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }
}

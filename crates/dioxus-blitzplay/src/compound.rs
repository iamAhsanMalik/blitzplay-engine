use crate::context::{use_player, PlayerContext};
use blitzplay_core::{format_timestamp, PlaybackStatus};
use blitzplay_dl::{DownloadQuality, DownloadRequest, DownloadStatus, DownloadTask};
use blitzplay_mpv::{create_default_backend_with_surface, MpvConfig};
use dioxus::prelude::*;
use std::path::PathBuf;

/// Internal reactive form state shared across `Player::Downloader*` compound parts.
#[derive(Clone, Copy)]
pub struct DownloaderFormContext {
    pub url: Signal<String>,
    pub quality: Signal<DownloadQuality>,
    pub output_dir: Signal<PathBuf>,
}

/// Accesses the nearest ancestor `Player::Downloader` form context.
pub fn use_downloader_form() -> DownloaderFormContext {
    use_context::<DownloaderFormContext>()
}

#[cfg(not(target_arch = "wasm32"))]
fn use_player_event_pump(ctx: PlayerContext) {
    use_future(move || async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_millis(60));
        loop {
            interval.tick().await;
            ctx.poll_events_and_sync();
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn use_player_event_pump(_ctx: PlayerContext) {}

/// Compound-style Dioxus 0.8 Player API (`Player::Root`, `Player::VideoSurface`,
/// `Player::Controls`, `Player::PlayPauseButton`, `Player::SeekBar`, `Player::VolumeControl`,
/// `Player::TimeDisplay`, and `Player::Downloader*`).
#[allow(non_snake_case)]
pub mod Player {
    use super::*;

    #[component]
    pub fn Root(
        #[props(default)] config: MpvConfig,
        #[props(default)] class: String,
        children: Element,
    ) -> Element {
        let ctx = use_context_provider(|| {
            let (backend, surface) = create_default_backend_with_surface(config.clone())
                .unwrap_or_else(|err| {
                    tracing::warn!("falling back to MockBackend: {err}");
                    (
                        Box::new(blitzplay_core::MockBackend::new()),
                        blitzplay_mpv::SharedFrameBuffer::new(),
                    )
                });
            PlayerContext::new(backend, surface)
        });
        use_player_event_pump(ctx);

        let status = (ctx.state)().status;

        rsx! {
            div {
                class: "{class}",
                "data-blitzplay-root": "true",
                "data-backend": "{ctx.backend_name()}",
                "data-status": "{status:?}",
                {children}
            }
        }
    }

    #[component]
    pub fn VideoSurface(#[props(default)] class: String, children: Element) -> Element {
        let ctx = use_player();
        let st = (ctx.state)();

        #[cfg(feature = "blitz-surface")]
        let widget_attr = use_hook(|| {
            let widget = blitzplay_mpv::BlitzVideoWidget::new(ctx.frame_buffer());
            dioxus_native_dom::CustomWidgetAttr::new(widget)
        });

        rsx! {
            div {
                class: "{class}",
                "data-blitzplay-surface": "true",
                "data-aspect": "{st.aspect.as_attr()}",
                "data-status": "{st.status:?}",
                {
                    #[cfg(feature = "blitz-surface")]
                    {
                        rsx! {
                            object {
                                "data": widget_attr,
                                style: "width: 100%; height: 100%; display: block;",
                            }
                        }
                    }
                    #[cfg(not(feature = "blitz-surface"))]
                    {
                        rsx! {}
                    }
                }
                {children}
            }
        }
    }

    #[component]
    pub fn Controls(#[props(default)] class: String, children: Element) -> Element {
        rsx! {
            div {
                class: "{class}",
                role: "toolbar",
                "aria-label": "Media playback controls",
                "data-blitzplay-controls": "true",
                {children}
            }
        }
    }

    #[component]
    pub fn PlayPauseButton(#[props(default)] class: String, children: Option<Element>) -> Element {
        let ctx = use_player();
        let playing = (ctx.state)().status == PlaybackStatus::Playing;
        let label = if playing { "Pause" } else { "Play" };

        rsx! {
            button {
                r#type: "button",
                class: "{class}",
                "aria-label": "{label}",
                "data-playing": if playing { "true" } else { "false" },
                onclick: move |_| ctx.toggle_play(),
                if let Some(custom) = children {
                    {custom}
                } else {
                    "{label}"
                }
            }
        }
    }

    #[component]
    pub fn SeekBar(#[props(default)] class: String) -> Element {
        let ctx = use_player();
        let st = (ctx.state)();
        let max_secs = st.duration_secs.max(1.0);

        rsx! {
            input {
                r#type: "range",
                class: "{class}",
                min: "0",
                max: "{max_secs}",
                step: "0.1",
                value: "{st.position_secs}",
                "aria-label": "Seek timeline",
                "data-blitzplay-seekbar": "true",
                oninput: move |ev| {
                    if let Ok(target) = ev.value().parse::<f64>() {
                        ctx.seek(target);
                    }
                },
            }
        }
    }

    #[component]
    pub fn VolumeControl(#[props(default)] class: String) -> Element {
        let ctx = use_player();
        let st = (ctx.state)();

        rsx! {
            div {
                class: "{class}",
                "data-blitzplay-volume": "true",
                button {
                    r#type: "button",
                    "aria-label": if st.muted { "Unmute" } else { "Mute" },
                    onclick: move |_| ctx.toggle_mute(),
                    if st.muted { "Unmute" } else { "Mute" }
                }
                input {
                    r#type: "range",
                    min: "0",
                    max: "200",
                    step: "1",
                    value: "{st.volume_pct}",
                    "aria-label": "Volume",
                    oninput: move |ev| {
                        if let Ok(vol) = ev.value().parse::<f64>() {
                            ctx.set_volume(vol);
                        }
                    },
                }
            }
        }
    }

    #[component]
    pub fn TimeDisplay(#[props(default)] class: String) -> Element {
        let ctx = use_player();
        let st = (ctx.state)();
        let current = format_timestamp(st.position_secs);
        let total = format_timestamp(st.duration_secs);

        rsx! {
            span {
                class: "{class}",
                "data-blitzplay-time": "true",
                "{current} / {total}"
            }
        }
    }

    /// Headless downloader compound root providing URL, quality, and output directory signals.
    #[component]
    pub fn Downloader(
        #[props(default)] default_output_dir: Option<PathBuf>,
        #[props(default)] class: String,
        children: Element,
    ) -> Element {
        let initial_dir = default_output_dir.unwrap_or_else(|| PathBuf::from("."));
        use_context_provider(|| DownloaderFormContext {
            url: Signal::new(String::new()),
            quality: Signal::new(DownloadQuality::Best),
            output_dir: Signal::new(initial_dir),
        });

        rsx! {
            div {
                class: "{class}",
                "data-blitzplay-downloader": "true",
                {children}
            }
        }
    }

    /// Controlled URL input bound to `Player::Downloader`.
    #[component]
    pub fn DownloaderUrlInput(
        #[props(default)] class: String,
        #[props(default = "Paste video or playlist URL...".to_string())] placeholder: String,
    ) -> Element {
        let mut form = use_downloader_form();
        let val = (form.url)();

        rsx! {
            input {
                r#type: "url",
                class: "{class}",
                placeholder: "{placeholder}",
                value: "{val}",
                "aria-label": "Media download URL",
                "data-blitzplay-dl-url": "true",
                oninput: move |ev| form.url.set(ev.value()),
            }
        }
    }

    /// Quality preset selector bound to `Player::Downloader`.
    #[component]
    pub fn DownloaderQualitySelect(#[props(default)] class: String) -> Element {
        let mut form = use_downloader_form();
        let current_key = (form.quality)().as_key();

        rsx! {
            select {
                class: "{class}",
                value: "{current_key}",
                "aria-label": "Download quality preset",
                "data-blitzplay-dl-quality": "true",
                onchange: move |ev| {
                    form.quality.set(DownloadQuality::from_key(&ev.value()));
                },
                option { value: "best", "Best Quality" }
                option { value: "2160p", "4K (2160p)" }
                option { value: "1080p", "Full HD (1080p)" }
                option { value: "720p", "HD (720p)" }
                option { value: "audio-mp3", "Audio (MP3)" }
                option { value: "audio-opus", "Audio (Opus)" }
            }
        }
    }

    /// Action button that starts a download using the current `Player::Downloader` form values.
    #[component]
    pub fn DownloaderStartButton(
        #[props(default)] class: String,
        #[props(default = true)] embed_subtitles: bool,
        #[props(default = true)] embed_thumbnail: bool,
        children: Option<Element>,
    ) -> Element {
        let ctx = use_player();
        let mut form = use_downloader_form();
        let disabled = (form.url)().trim().is_empty();

        rsx! {
            button {
                r#type: "button",
                class: "{class}",
                disabled: disabled,
                "data-blitzplay-dl-start": "true",
                onclick: move |_| {
                    let url = form.url.peek().trim().to_string();
                    if url.is_empty() {
                        return;
                    }
                    let req = DownloadRequest {
                        url,
                        output_dir: form.output_dir.peek().clone(),
                        quality: form.quality.peek().clone(),
                        embed_subtitles,
                        embed_thumbnail,
                        subtitle_langs: None,
                        allow_playlist: false,
                    };
                    ctx.start_download(req);
                    form.url.set(String::new());
                },
                if let Some(custom) = children {
                    {custom}
                } else {
                    "Download"
                }
            }
        }
    }

    /// Renders all active and historical download tasks from `PlayerContext::downloads`.
    #[component]
    pub fn DownloaderTaskList(#[props(default)] class: String) -> Element {
        let ctx = use_player();
        let tasks = (ctx.downloads)();

        rsx! {
            div {
                class: "{class}",
                role: "list",
                "aria-label": "Downloads",
                "data-blitzplay-dl-list": "true",
                for task in tasks {
                    DownloaderTaskRow { key: "{task.id}", task }
                }
            }
        }
    }

    /// Single headless download task row with status, progress percentage, and cancel/remove actions.
    #[component]
    pub fn DownloaderTaskRow(task: DownloadTask, #[props(default)] class: String) -> Element {
        let ctx = use_player();
        let id_cancel = task.id.clone();
        let id_remove = task.id.clone();
        let is_active = matches!(
            task.status,
            DownloadStatus::Queued
                | DownloadStatus::FetchingMetadata
                | DownloadStatus::Downloading
                | DownloadStatus::PostProcessing
        );
        let pct = format!("{:.0}%", task.progress.percent.clamp(0.0, 100.0));

        rsx! {
            div {
                class: "{class}",
                role: "listitem",
                "data-blitzplay-dl-row": "{task.id}",
                "data-status": "{task.status:?}",
                span { "{task.title}" }
                span { "{pct}" }
                if is_active {
                    button {
                        r#type: "button",
                        "aria-label": "Cancel download",
                        onclick: move |_| ctx.cancel_download(&id_cancel),
                        "Cancel"
                    }
                } else {
                    button {
                        r#type: "button",
                        "aria-label": "Remove download",
                        onclick: move |_| ctx.remove_download(&id_remove),
                        "Remove"
                    }
                }
            }
        }
    }
}

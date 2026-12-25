use crate::context::{use_player, PlayerContext};
use blitzplay_core::{format_timestamp, PlaybackStatus};
use blitzplay_mpv::{create_default_backend, MpvConfig};
use dioxus::prelude::*;

/// Compound-style Dioxus 0.8 Player API (`Player::Root`, `Player::VideoSurface`,
/// `Player::Controls`, `Player::PlayPauseButton`, `Player::SeekBar`, `Player::VolumeControl`,
/// `Player::TimeDisplay`).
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
            let backend = create_default_backend(config.clone()).unwrap_or_else(|err| {
                tracing::warn!("falling back to MockBackend: {err}");
                Box::new(blitzplay_core::MockBackend::new())
            });
            PlayerContext::new(backend)
        });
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

        rsx! {
            div {
                class: "{class}",
                "data-blitzplay-surface": "true",
                "data-aspect": "{st.aspect.as_attr()}",
                "data-status": "{st.status:?}",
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
}

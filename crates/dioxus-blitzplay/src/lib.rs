pub mod compound;
pub mod context;

pub use blitzplay_core as core;
pub use blitzplay_dl as downloader;
pub use blitzplay_mpv as mpv;
pub use compound::{use_downloader_form, DownloaderFormContext, Player};
pub use context::{use_player, PlayerContext};

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::prelude::*;

    #[component]
    fn DemoPlayer() -> Element {
        rsx! {
            Player::Root { class: "bp-shell",
                Player::VideoSurface { class: "bp-stage" }
                Player::Controls { class: "bp-bar",
                    Player::PlayPauseButton {}
                    Player::SeekBar {}
                    Player::TimeDisplay {}
                    Player::VolumeControl {}
                }
                Player::Downloader { class: "bp-dl",
                    Player::DownloaderUrlInput {}
                    Player::DownloaderQualitySelect {}
                    Player::DownloaderStartButton {}
                    Player::DownloaderTaskList {}
                }
            }
        }
    }

    #[test]
    fn renders_compound_player_and_downloader_via_ssr() {
        let mut dom = VirtualDom::new(DemoPlayer);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("data-blitzplay-root=\"true\""));
        assert!(html.contains("data-blitzplay-surface=\"true\""));
        assert!(html.contains("data-blitzplay-controls=\"true\""));
        assert!(html.contains("data-blitzplay-seekbar=\"true\""));
        assert!(html.contains("data-blitzplay-time=\"true\""));
        assert!(html.contains("data-blitzplay-volume=\"true\""));
        assert!(html.contains("00:00 / 00:00"));
        assert!(html.contains("data-blitzplay-downloader=\"true\""));
        assert!(html.contains("data-blitzplay-dl-url=\"true\""));
        assert!(html.contains("data-blitzplay-dl-quality=\"true\""));
        assert!(html.contains("data-blitzplay-dl-start=\"true\""));
        assert!(html.contains("data-blitzplay-dl-list=\"true\""));
    }
}

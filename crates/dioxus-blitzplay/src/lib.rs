pub mod compound;
pub mod context;

pub use blitzplay_core as core;
pub use blitzplay_dl as downloader;
pub use blitzplay_mpv as mpv;
pub use compound::Player;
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
            }
        }
    }

    #[test]
    fn renders_compound_player_components_via_ssr() {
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
    }
}

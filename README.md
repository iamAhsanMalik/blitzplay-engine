# blitzplay-engine

Decoupled Rust media playback engine (`libmpv2` + Blitz Native GPU frame bridge), thin async `yt-dlp` downloader, and headless compound-style Dioxus 0.8 `Player` API built to power [BlitzPlay](https://github.com/iamAhsanMalik/BlitzPlay) and any third-party Dioxus app.

## Workspace Crates

| Crate | Purpose |
|---|---|
| `crates/blitzplay-core` | Pure-Rust `PlaybackBackend` trait, `PlaybackState`, `PlaybackQueue`, 10-band EQ, spatializer, A-B loop, chapters, and deterministic `MockBackend`. |
| `crates/blitzplay-mpv` | `libmpv2` (v7.0.1+) backend behind optional `mpv-native` feature, `lavfi` EQ/spatializer filter builders, JSON track/chapter parsers, and lock-light `SharedFrameBuffer` for Blitz `wgpu` rendering. |
| `crates/blitzplay-dl` | Thin async `yt-dlp` manager with JSON progress streaming, `SHA2-256SUMS` verification, Windows `CREATE_NO_WINDOW` handling, `ffmpeg` probing, and `yt-dlp -U` self-update. |
| `crates/dioxus-blitzplay` | Headless compound-style Dioxus 0.8 API (`Player::Root`, `Player::VideoSurface`, `Player::Controls`, `Player::PlayPauseButton`, `Player::SeekBar`, `Player::VolumeControl`, `Player::TimeDisplay`, `use_player()`). |

## Compound API Example

```rust
use dioxus::prelude::*;
use dioxus_blitzplay::{Player, use_player};

#[component]
fn App() -> Element {
    rsx! {
        Player::Root {
            Player::VideoSurface { class: "stage" }
            Player::Controls { class: "bar",
                Player::PlayPauseButton {}
                Player::SeekBar {}
                Player::TimeDisplay {}
                Player::VolumeControl {}
            }
        }
    }
}
```

## Automated Sync

- **Upstream Sync**: `.github/dependabot.yml` + `.github/workflows/upstream-sync.yml` track `DioxusLabs/dioxus`, `libmpv2`, and `yt-dlp/yt-dlp` weekly, running `cargo clippy` (including `mpv-native`) and `cargo test` before opening a PR.
- **Downstream Sync**: `.github/workflows/notify-downstream.yml` dispatches `blitzplay-engine-updated` to `iamAhsanMalik/BlitzPlay` on pushes to `main` or `v*` tags (configure `DOWNSTREAM_SYNC_TOKEN` repository secret with `contents: write` on `BlitzPlay`).

## License

Dual-licensed under MIT OR Apache-2.0. When enabling the optional `mpv-native` feature, dynamically linked `libmpv` is subject to LGPL-2.1+.

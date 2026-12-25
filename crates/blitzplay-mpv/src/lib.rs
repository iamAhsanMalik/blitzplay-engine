#[cfg(feature = "blitz-surface")]
pub mod blitz_widget;
pub mod config;
pub mod lavfi;
#[cfg(feature = "mpv-native")]
pub mod mpv_backend;
pub mod surface;
#[cfg(feature = "mpv-native")]
pub mod sw_render;

#[cfg(feature = "blitz-surface")]
pub use blitz_widget::BlitzVideoWidget;
pub use config::{HwDecMode, MpvConfig};
pub use lavfi::{build_audio_filter_chain, parse_chapter_list_json, parse_track_list_json};
#[cfg(feature = "mpv-native")]
pub use mpv_backend::MpvBackend;
pub use surface::SharedFrameBuffer;
#[cfg(feature = "mpv-native")]
pub use sw_render::MpvSwRenderer;

#[cfg(not(feature = "mpv-native"))]
use blitzplay_core::MockBackend;
use blitzplay_core::{EngineResult, PlaybackBackend};

/// Constructs the best available backend and its paired [`SharedFrameBuffer`]:
/// [`MpvBackend`] when built with `mpv-native`, or [`MockBackend`] on Web/WASM and
/// headless CI environments without `libmpv`.
pub fn create_default_backend_with_surface(
    config: MpvConfig,
) -> EngineResult<(Box<dyn PlaybackBackend>, SharedFrameBuffer)> {
    #[cfg(feature = "mpv-native")]
    {
        let backend = MpvBackend::new(config)?;
        let surface = backend.frame_buffer();
        Ok((Box::new(backend), surface))
    }
    #[cfg(not(feature = "mpv-native"))]
    {
        let _ = config;
        Ok((Box::new(MockBackend::new()), SharedFrameBuffer::new()))
    }
}

/// Constructs the best available backend without returning the surface handle.
pub fn create_default_backend(config: MpvConfig) -> EngineResult<Box<dyn PlaybackBackend>> {
    create_default_backend_with_surface(config).map(|(b, _)| b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitzplay_core::{EqConfig, SpatializerConfig, TrackKind, VideoFrame};

    #[test]
    fn lavfi_chain_respects_disabled_and_enabled_eq() {
        let off = build_audio_filter_chain(&EqConfig::default(), &SpatializerConfig::default());
        assert!(off.is_empty());

        let mut eq = EqConfig {
            enabled: true,
            preamp_db: 3.0,
            bands_db: [0.0; 10],
        };
        eq.bands_db[0] = 6.0; // 31 Hz
        eq.bands_db[9] = -4.5; // 16000 Hz
        let spatial = SpatializerConfig {
            enabled: true,
            room_size: 0.5,
            width: 0.6,
            wet: 0.4,
        };
        let chain = build_audio_filter_chain(&eq, &spatial);
        assert!(chain.contains("volume=3.00dB"));
        assert!(chain.contains("equalizer=f=31:"));
        assert!(chain.contains("equalizer=f=16000:"));
        assert!(chain.contains("extrastereo=m="));
        assert!(chain.contains("aecho="));
    }

    #[test]
    fn parses_mpv_track_and_chapter_json() {
        let tracks_json = r#"[
            {"id":1,"type":"video","codec":"hevc","selected":true},
            {"id":1,"type":"audio","lang":"eng","codec":"aac","selected":true},
            {"id":2,"type":"sub","title":"Urdu RTL","lang":"ur","external":true,"selected":true}
        ]"#;
        let tracks = parse_track_list_json(tracks_json).unwrap();
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[2].kind, TrackKind::Subtitle);
        assert_eq!(tracks[2].title.as_deref(), Some("Urdu RTL"));

        let chapters_json = r#"[{"title":"Intro","time":0.0},{"time":142.5}]"#;
        let chapters = parse_chapter_list_json(chapters_json).unwrap();
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[1].title, "Chapter 2");
        assert_eq!(chapters[1].start_secs, 142.5);
    }

    #[test]
    fn shared_frame_buffer_skips_stale_generations() {
        let buf = SharedFrameBuffer::new();
        assert!(buf.latest().is_none());
        assert!(!buf.has_newer(0));

        let g1 = buf.publish_rgba(2, 2, vec![255; 16], 42);
        assert_eq!(g1, 1);
        assert!(buf.has_newer(0));
        assert!(!buf.has_newer(1));
        assert!(buf.take_if_newer(0).is_some());
        assert!(buf.take_if_newer(1).is_none());

        buf.publish(VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            pts_ms: 84,
            generation: 2,
        });
        assert_eq!(buf.latest_generation(), 2);
        assert!(buf.take_if_newer(1).is_some());
    }
}

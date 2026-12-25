pub mod config;
pub mod lavfi;
#[cfg(feature = "mpv-native")]
pub mod mpv_backend;
pub mod surface;

pub use config::{HwDecMode, MpvConfig};
pub use lavfi::{build_audio_filter_chain, parse_chapter_list_json, parse_track_list_json};
#[cfg(feature = "mpv-native")]
pub use mpv_backend::MpvBackend;
pub use surface::SharedFrameBuffer;

use blitzplay_core::{EngineResult, MockBackend, PlaybackBackend};

/// Constructs the best available backend: [`MpvBackend`] when built with `mpv-native`,
/// or [`MockBackend`] on Web/WASM and headless CI environments without `libmpv`.
pub fn create_default_backend(config: MpvConfig) -> EngineResult<Box<dyn PlaybackBackend>> {
    #[cfg(feature = "mpv-native")]
    {
        Ok(Box::new(MpvBackend::new(config)?))
    }
    #[cfg(not(feature = "mpv-native"))]
    {
        let _ = config;
        Ok(Box::new(MockBackend::new()))
    }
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
        buf.publish(VideoFrame {
            width: 2,
            height: 2,
            rgba: vec![0; 16],
            pts_ms: 42,
            generation: 1,
        });
        assert!(buf.take_if_newer(0).is_some());
        assert!(buf.take_if_newer(1).is_none());
    }
}

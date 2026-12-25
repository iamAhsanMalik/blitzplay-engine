use blitzplay_core::{
    Chapter, EqConfig, SpatializerConfig, TrackInfo, TrackKind, EQ_FREQUENCIES_HZ,
};
use serde::Deserialize;

/// Builds an mpv `af` (audio filter) chain string for the 10-band graphic EQ + Spatializer.
///
/// Returns an empty string when both EQ and Spatializer are disabled so mpv clears `af`.
pub fn build_audio_filter_chain(eq: &EqConfig, spatializer: &SpatializerConfig) -> String {
    let mut filters = Vec::new();

    if eq.enabled {
        let clamped = eq.clamped();
        if clamped.preamp_db.abs() > f64::EPSILON {
            filters.push(format!("lavfi=[volume={:.2}dB]", clamped.preamp_db));
        }
        for (freq, gain_db) in EQ_FREQUENCIES_HZ.iter().zip(clamped.bands_db.iter()) {
            if gain_db.abs() > 0.05 {
                filters.push(format!(
                    "lavfi=[equalizer=f={freq}:width_type=o:w=1.0:g={gain_db:.2}]"
                ));
            }
        }
    }

    if spatializer.enabled {
        let width = (1.0 + spatializer.width.clamp(0.0, 1.0) * 1.5).clamp(1.0, 2.5);
        filters.push(format!("lavfi=[extrastereo=m={width:.2}]"));

        let wet = spatializer.wet.clamp(0.0, 1.0);
        if wet > 0.01 {
            let delay_ms = (20.0 + spatializer.room_size.clamp(0.0, 1.0) * 80.0).round() as u32;
            let decay = (0.15 + wet * 0.45).clamp(0.1, 0.7);
            filters.push(format!("lavfi=[aecho=0.8:0.88:{delay_ms}:{decay:.2}]"));
        }
    }

    filters.join(",")
}

#[derive(Debug, Deserialize)]
struct MpvRawTrack {
    id: i64,
    #[serde(rename = "type")]
    track_type: String,
    title: Option<String>,
    lang: Option<String>,
    codec: Option<String>,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    external: bool,
}

/// Parses mpv's JSON `track-list` property string (used in `libmpv2` v5+ where `MpvNode` was removed).
pub fn parse_track_list_json(json: &str) -> Result<Vec<TrackInfo>, serde_json::Error> {
    let raw: Vec<MpvRawTrack> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .filter_map(|t| {
            let kind = match t.track_type.as_str() {
                "video" => TrackKind::Video,
                "audio" => TrackKind::Audio,
                "sub" => TrackKind::Subtitle,
                _ => return None,
            };
            Some(TrackInfo {
                id: t.id,
                kind,
                title: t.title,
                lang: t.lang,
                codec: t.codec,
                selected: t.selected,
                external: t.external,
            })
        })
        .collect())
}

#[derive(Debug, Deserialize)]
struct MpvRawChapter {
    title: Option<String>,
    time: f64,
}

/// Parses mpv's JSON `chapter-list` property string.
pub fn parse_chapter_list_json(json: &str) -> Result<Vec<Chapter>, serde_json::Error> {
    let raw: Vec<MpvRawChapter> = serde_json::from_str(json)?;
    Ok(raw
        .into_iter()
        .enumerate()
        .map(|(idx, c)| Chapter {
            title: c.title.unwrap_or_else(|| format!("Chapter {}", idx + 1)),
            start_secs: c.time.max(0.0),
        })
        .collect())
}

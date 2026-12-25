pub mod error;
pub mod queue;
pub mod traits;
pub mod types;

pub use error::{EngineError, EngineResult};
pub use queue::{PlaybackQueue, QueueEntry};
pub use traits::{MockBackend, PlaybackBackend};
pub use types::{
    format_timestamp, AbLoop, AspectMode, Chapter, EqConfig, MediaSource, PlaybackState,
    PlaybackStatus, PlayerEvent, RepeatMode, SpatializerConfig, TrackInfo, TrackKind,
    VideoEffectsConfig, VideoFrame, EQ_FREQUENCIES_HZ,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_backend_lifecycle_and_validation() {
        let mut backend = MockBackend::new().with_duration(300.0);
        assert_eq!(backend.backend_name(), "mock");
        assert!(backend.load(MediaSource::Url("   ".into())).is_err());

        backend
            .load(MediaSource::Url("https://example.com/movie.mkv".into()))
            .unwrap();
        assert_eq!(backend.state().status, PlaybackStatus::Playing);
        assert_eq!(backend.state().title, "movie.mkv");

        backend.seek(450.0).unwrap();
        assert_eq!(backend.state().position_secs, 300.0);
        assert!(backend.seek(f64::NAN).is_err());

        backend.set_volume(250.0).unwrap();
        assert_eq!(backend.state().volume_pct, 200.0);

        backend.set_speed(2.0).unwrap();
        assert_eq!(backend.state().speed, 2.0);
        assert!(backend.set_speed(0.0).is_err());

        assert!(backend
            .set_ab_loop(AbLoop {
                a_secs: Some(30.0),
                b_secs: Some(10.0)
            })
            .is_err());
        backend
            .set_ab_loop(AbLoop {
                a_secs: Some(10.0),
                b_secs: Some(30.0),
            })
            .unwrap();

        let events = backend.poll_events();
        assert!(events.len() >= 2);
        assert!(backend.poll_events().is_empty());
    }

    #[test]
    fn queue_repeat_navigation() {
        let mut q = PlaybackQueue::new();
        q.push(QueueEntry {
            id: "1".into(),
            title: "First".into(),
            source: MediaSource::Url("https://example.com/1.mp4".into()),
        });
        q.push(QueueEntry {
            id: "2".into(),
            title: "Second".into(),
            source: MediaSource::Url("https://example.com/2.mp4".into()),
        });
        assert_eq!(q.current().unwrap().id, "1");
        assert_eq!(q.next_entry().unwrap().id, "2");
        assert!(q.next_entry().is_none());

        q.repeat = RepeatMode::All;
        assert_eq!(q.next_entry().unwrap().id, "1");
        assert_eq!(q.prev_entry().unwrap().id, "2");
    }

    #[test]
    fn timestamp_formatting() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(125.9), "02:05");
        assert_eq!(format_timestamp(3661.0), "01:01:01");
    }
}

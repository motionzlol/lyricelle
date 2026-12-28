//! Playback-time formatting.

use std::time::{Duration, Instant};

use crate::now_playing::PlaybackTiming;

#[derive(Clone, Copy)]
pub(super) struct TimeAnchor {
    pub(super) timing: PlaybackTiming,
    pub(super) captured_at: Instant,
}

fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds.floor() as u64
    } else {
        0
    };
    format!("{}:{:02}", total / 60, total % 60)
}

/// Back-dates the reader's receipt instant by the frame's transit time so the
/// anchor refers to when the adapter sampled the timing.
pub(super) fn anchor_captured_at(observed_at: Instant, transit: Duration) -> Instant {
    observed_at.checked_sub(transit).unwrap_or(observed_at)
}

/// Renders `elapsed / duration` for a timing anchor sampled
/// `elapsed_since_anchor` seconds ago.
pub(super) fn format_progress(timing: &PlaybackTiming, elapsed_since_anchor: f64) -> String {
    let elapsed = timing.elapsed + timing.rate * elapsed_since_anchor.max(0.0);
    let elapsed = if elapsed.is_finite() {
        elapsed.max(0.0)
    } else {
        0.0
    };
    let duration = if timing.duration.is_finite() {
        timing.duration.max(0.0)
    } else {
        0.0
    };
    let elapsed = if duration > 0.0 {
        elapsed.min(duration)
    } else {
        elapsed
    };

    if duration > 0.0 {
        format!("{} / {}", format_time(elapsed), format_time(duration))
    } else if elapsed > 0.0 || timing.rate > 0.0 {
        format_time(elapsed)
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{anchor_captured_at, format_progress, format_time};
    use crate::now_playing::PlaybackTiming;
    use std::time::{Duration, Instant};

    #[test]
    fn anchor_time_is_backdated_by_transport() {
        let observed_at = Instant::now();
        assert_eq!(anchor_captured_at(observed_at, Duration::ZERO), observed_at);

        let transit = Duration::from_millis(40);
        let captured_at = anchor_captured_at(observed_at, transit);
        assert_eq!(observed_at.duration_since(captured_at), transit);

        assert_eq!(
            anchor_captured_at(observed_at, Duration::from_secs(u64::MAX)),
            observed_at
        );
    }

    #[test]
    fn backdated_anchor_excludes_the_transport_delay() {
        let observed_at = Instant::now();
        let transit = Duration::from_millis(40);
        let captured_at = anchor_captured_at(observed_at, transit);
        let elapsed_at_observed = 15.0
            + observed_at
                .saturating_duration_since(captured_at)
                .as_secs_f64();
        assert!((elapsed_at_observed - 15.04).abs() < 1e-9);
    }

    #[test]
    fn formats_times_as_minutes_and_two_digit_seconds() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(15.9), "0:15");
        assert_eq!(format_time(59.9), "0:59");
        assert_eq!(format_time(60.0), "1:00");
        assert_eq!(format_time(222.7), "3:42");
        assert_eq!(format_time(f64::NAN), "0:00");
    }

    #[test]
    fn formats_elapsed_out_of_duration() {
        let timing = PlaybackTiming {
            elapsed: 15.4,
            duration: 222.7,
            rate: 1.0,
        };
        assert_eq!(format_progress(&timing, 0.0), "0:15 / 3:42");
    }

    #[test]
    fn extrapolates_while_playing_and_holds_while_paused() {
        let timing = PlaybackTiming {
            elapsed: 15.0,
            duration: 222.0,
            rate: 1.0,
        };
        assert_eq!(format_progress(&timing, 1.8), "0:16 / 3:42");

        let paused = PlaybackTiming {
            rate: 0.0,
            ..timing
        };
        assert_eq!(format_progress(&paused, 100.0), "0:15 / 3:42");
    }

    #[test]
    fn clamps_elapsed_to_duration() {
        let timing = PlaybackTiming {
            elapsed: 15.0,
            duration: 222.0,
            rate: 1.0,
        };
        assert_eq!(format_progress(&timing, 500.0), "3:42 / 3:42");
    }

    #[test]
    fn handles_unknown_duration() {
        let idle = PlaybackTiming::default();
        assert_eq!(format_progress(&idle, 5.0), "");

        let playing = PlaybackTiming {
            elapsed: 0.0,
            duration: 0.0,
            rate: 1.0,
        };
        assert_eq!(format_progress(&playing, 0.0), "0:00");

        let counted = PlaybackTiming {
            elapsed: 75.0,
            duration: 0.0,
            rate: 0.0,
        };
        assert_eq!(format_progress(&counted, 0.0), "1:15");
    }
}

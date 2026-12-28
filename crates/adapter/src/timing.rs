//! Playback timing extrapolation and the shared monotonic clock.

use std::time::Instant;

use crate::ffi::{clock_gettime_nsec_np, CLOCK_UPTIME_RAW};

const MAX_RATE: f64 = 16.0;

/// The raw timing fields reported by MediaRemote.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct RawTiming {
    pub(super) elapsed: f64,
    pub(super) duration: f64,
    pub(super) rate: f64,
    pub(super) timestamp: Option<f64>,
}

impl RawTiming {
    fn sanitized(mut self) -> Self {
        self.elapsed = sanitize_non_negative(self.elapsed);
        self.duration = sanitize_non_negative(self.duration);
        self.rate = if self.rate.is_finite() {
            self.rate.clamp(0.0, MAX_RATE)
        } else {
            0.0
        };
        self.timestamp = self.timestamp.filter(|value| value.is_finite());
        self
    }

    fn same_identity(&self, other: &Self) -> bool {
        self.elapsed == other.elapsed
            && self.rate == other.rate
            && self.timestamp == other.timestamp
    }
}

/// A sanitized timing sample and the instants at which it was taken.
#[derive(Clone, Copy, Debug)]
pub(super) struct TimingObservation {
    raw: RawTiming,
    sampled_at: Instant,
    sampled_unix: Option<f64>,
}

impl TimingObservation {
    pub(super) fn new(raw: RawTiming, sampled_at: Instant, sampled_unix: Option<f64>) -> Self {
        Self {
            raw: raw.sanitized(),
            sampled_at,
            sampled_unix: sampled_unix.filter(|value| value.is_finite()),
        }
    }
}

impl Default for TimingObservation {
    fn default() -> Self {
        Self {
            raw: RawTiming::default(),
            sampled_at: Instant::now(),
            sampled_unix: None,
        }
    }
}

/// Playback position formatted for the app and adapter frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Timing {
    pub(super) elapsed: f64,
    pub(super) duration: f64,
    pub(super) rate: f64,
}

#[derive(Clone, Copy, Debug)]
struct Anchor {
    raw: RawTiming,
    elapsed_at_sample: f64,
    sampled_at: Instant,
}

/// Keeps one trajectory for an unchanged MediaRemote timing tuple and
/// re-anchors whenever the player reports a new elapsed/rate/timestamp pair.
#[derive(Debug, Default)]
pub(super) struct TimingTracker {
    anchor: Option<Anchor>,
}

impl TimingTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn reset(&mut self) {
        self.anchor = None;
    }

    pub(super) fn observe(&mut self, observation: TimingObservation, now: Instant) -> Timing {
        let raw = observation.raw;
        let anchor = match self.anchor {
            Some(mut anchor) if anchor.raw.same_identity(&raw) => {
                // Duration can arrive or change without moving the clock.
                anchor.raw = raw;
                self.anchor = Some(anchor);
                anchor
            }
            _ => {
                let elapsed_at_sample = match (observation.sampled_unix, raw.timestamp) {
                    (Some(sampled_unix), Some(timestamp)) => {
                        raw.elapsed + (sampled_unix - timestamp) * raw.rate
                    }
                    _ => raw.elapsed,
                };
                let anchor = Anchor {
                    raw,
                    elapsed_at_sample,
                    sampled_at: observation.sampled_at,
                };
                self.anchor = Some(anchor);
                anchor
            }
        };

        let age = now
            .saturating_duration_since(anchor.sampled_at)
            .as_secs_f64();
        let elapsed = anchor.elapsed_at_sample + anchor.raw.rate * age;
        Timing {
            elapsed: clamp_elapsed(elapsed, anchor.raw.duration),
            duration: anchor.raw.duration,
            rate: anchor.raw.rate,
        }
    }
}

fn sanitize_non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn clamp_elapsed(elapsed: f64, duration: f64) -> f64 {
    if elapsed.is_nan() {
        return 0.0;
    }
    let elapsed = elapsed.max(0.0);
    if duration > 0.0 {
        elapsed.min(duration)
    } else if elapsed.is_finite() {
        elapsed
    } else {
        0.0
    }
}

/// Monotonic uptime in nanoseconds, shared by the helper and the app.
pub(super) fn monotonic_ns() -> u64 {
    // SAFETY: CLOCK_UPTIME_RAW is a valid clock identifier on macOS.
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}

#[cfg(test)]
mod tests {
    use super::{monotonic_ns, RawTiming, Timing, TimingObservation, TimingTracker};
    use std::time::{Duration, Instant};

    fn raw(elapsed: f64, duration: f64, rate: f64, timestamp: Option<f64>) -> RawTiming {
        RawTiming {
            elapsed,
            duration,
            rate,
            timestamp,
        }
    }

    fn observe(
        tracker: &mut TimingTracker,
        raw: RawTiming,
        sampled_at: Instant,
        sampled_unix: Option<f64>,
        now: Instant,
    ) -> Timing {
        tracker.observe(TimingObservation::new(raw, sampled_at, sampled_unix), now)
    }

    #[test]
    fn anchors_elapsed_from_past_timestamp() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let timing = observe(
            &mut tracker,
            raw(10.0, 200.0, 1.0, Some(1000.0)),
            start,
            Some(1005.0),
            start,
        );
        assert_eq!(
            timing,
            Timing {
                elapsed: 15.0,
                duration: 200.0,
                rate: 1.0,
            }
        );

        let later = start + Duration::from_millis(500);
        let timing = observe(
            &mut tracker,
            raw(10.0, 200.0, 1.0, Some(1000.0)),
            later,
            Some(1005.5),
            later,
        );
        assert!((timing.elapsed - 15.5).abs() < 1e-9);
    }

    #[test]
    fn unchanged_tuple_ignores_wall_clock_step() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        observe(
            &mut tracker,
            raw(10.0, 200.0, 1.0, Some(1000.0)),
            start,
            Some(1005.0),
            start,
        );

        let later = start + Duration::from_secs(1);
        let timing = observe(
            &mut tracker,
            raw(10.0, 200.0, 1.0, Some(1000.0)),
            later,
            Some(2005.0),
            later,
        );
        assert!((timing.elapsed - 16.0).abs() < 1e-9);
    }

    #[test]
    fn changed_tuple_reanchors() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        observe(
            &mut tracker,
            raw(10.0, 200.0, 1.0, Some(1000.0)),
            start,
            Some(1005.0),
            start,
        );

        let later = start + Duration::from_secs(1);
        let timing = observe(
            &mut tracker,
            raw(50.0, 200.0, 1.0, Some(1020.0)),
            later,
            Some(1021.0),
            later,
        );
        assert!((timing.elapsed - 51.0).abs() < 1e-9);

        let resumed = later + Duration::from_secs(1);
        let timing = observe(
            &mut tracker,
            raw(51.0, 200.0, 0.0, Some(1022.0)),
            resumed,
            Some(1023.0),
            resumed,
        );
        assert!((timing.elapsed - 51.0).abs() < 1e-9);
    }

    #[test]
    fn missing_timestamp_holds_continuity_until_raw_changes() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let timing = observe(
            &mut tracker,
            raw(50.0, 200.0, 1.0, None),
            start,
            None,
            start,
        );
        assert!((timing.elapsed - 50.0).abs() < 1e-9);

        let later = start + Duration::from_millis(500);
        let timing = observe(
            &mut tracker,
            raw(50.0, 200.0, 1.0, None),
            later,
            None,
            later,
        );
        assert!((timing.elapsed - 50.5).abs() < 1e-9);

        let timing = observe(
            &mut tracker,
            raw(60.0, 200.0, 1.0, None),
            later,
            None,
            later,
        );
        assert!((timing.elapsed - 60.0).abs() < 1e-9);
    }

    #[test]
    fn future_timestamp_stays_zero_until_reference_passes() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let before = observe(
            &mut tracker,
            raw(0.0, 100.0, 1.0, Some(1010.0)),
            start,
            Some(1000.0),
            start,
        );
        assert_eq!(before.elapsed, 0.0);

        let mid = start + Duration::from_secs(5);
        let mid_timing = observe(
            &mut tracker,
            raw(0.0, 100.0, 1.0, Some(1010.0)),
            mid,
            Some(1005.0),
            mid,
        );
        assert_eq!(mid_timing.elapsed, 0.0);

        let after = start + Duration::from_secs(11);
        let after_timing = observe(
            &mut tracker,
            raw(0.0, 100.0, 1.0, Some(1010.0)),
            after,
            Some(1011.0),
            after,
        );
        assert!((after_timing.elapsed - 1.0).abs() < 1e-9);
    }

    #[test]
    fn paused_rate_holds_elapsed() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        observe(
            &mut tracker,
            raw(15.0, 200.0, 0.0, Some(1000.0)),
            start,
            Some(1001.0),
            start,
        );
        let later = start + Duration::from_secs(10);
        let timing = observe(
            &mut tracker,
            raw(15.0, 200.0, 0.0, Some(1000.0)),
            later,
            Some(1011.0),
            later,
        );
        assert_eq!(timing.elapsed, 15.0);
    }

    #[test]
    fn duration_caps_output_and_updates_without_reanchor() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let timing = observe(
            &mut tracker,
            raw(99.0, 100.0, 1.0, Some(1000.0)),
            start,
            Some(1000.0),
            start,
        );
        assert_eq!(timing.elapsed, 99.0);

        let later = start + Duration::from_secs(2);
        let timing = observe(
            &mut tracker,
            raw(99.0, 150.0, 1.0, Some(1000.0)),
            later,
            Some(1002.0),
            later,
        );
        assert!((timing.elapsed - 101.0).abs() < 1e-9);
        assert_eq!(timing.duration, 150.0);

        let timing = observe(
            &mut tracker,
            raw(99.0, 100.0, 1.0, Some(1000.0)),
            later,
            Some(1002.0),
            later,
        );
        assert_eq!(timing.elapsed, 100.0);
    }

    #[test]
    fn reset_starts_new_anchor_for_identical_raw_zero() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        observe(&mut tracker, raw(0.0, 0.0, 1.0, None), start, None, start);
        let later = start + Duration::from_secs(10);
        let timing = observe(&mut tracker, raw(0.0, 0.0, 1.0, None), later, None, later);
        assert!((timing.elapsed - 10.0).abs() < 1e-9);

        tracker.reset();
        let timing = observe(&mut tracker, raw(0.0, 0.0, 1.0, None), later, None, later);
        assert_eq!(timing.elapsed, 0.0);
    }

    #[test]
    fn sanitizes_bad_raw_timing() {
        let sanitized = RawTiming {
            elapsed: f64::NAN,
            duration: -5.0,
            rate: f64::INFINITY,
            timestamp: Some(f64::NAN),
        }
        .sanitized();
        assert_eq!(
            sanitized,
            RawTiming {
                elapsed: 0.0,
                duration: 0.0,
                rate: 0.0,
                timestamp: None,
            }
        );

        let clamped = RawTiming {
            rate: 100.0,
            ..sanitized
        }
        .sanitized();
        assert_eq!(clamped.rate, 16.0);

        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let timing = observe(
            &mut tracker,
            RawTiming {
                elapsed: -1.0,
                duration: f64::NAN,
                rate: -2.0,
                timestamp: None,
            },
            start,
            None,
            start,
        );
        assert_eq!(timing, Timing::default());
    }

    #[test]
    fn monotonic_clock_is_available() {
        let first = monotonic_ns();
        let second = monotonic_ns();
        assert!(second >= first);
    }
}

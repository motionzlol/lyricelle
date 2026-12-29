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

/// How far before a track change was noticed a fresh timestamp may sit.
/// MediaRemote updates can land a poll later than the actual track switch.
const TRACK_CHANGE_SLACK_SECONDS: f64 = 1.5;
/// An unchanged tuple's anchor is nudged toward the wall-clock value when it
/// is off by more than this, so a small anchor error does not stick for the
/// rest of the track.
const DRIFT_CORRECTION_THRESHOLD: f64 = 0.1;
/// Bigger differences are treated as wall-clock steps, not anchor errors.
const DRIFT_CORRECTION_LIMIT: f64 = 3.0;
/// A timestamp that would put the track this far past its duration is stale.
const STALE_TIMESTAMP_OVERFLOW_SECONDS: f64 = 2.0;

#[derive(Clone, Copy, Debug)]
struct Anchor {
    raw: RawTiming,
    elapsed_at_sample: f64,
    sampled_at: Instant,
}

/// Remembers the old track's tuple and the time the change was noticed so
/// stale timing carried over from the previous track is not trusted.
#[derive(Clone, Copy, Debug)]
struct TrackChangeGuard {
    changed_unix: Option<f64>,
    previous_raw: Option<RawTiming>,
}

/// Keeps one trajectory for an unchanged MediaRemote timing tuple and
/// re-anchors whenever the player reports a new elapsed/rate/timestamp pair.
#[derive(Debug, Default)]
pub(super) struct TimingTracker {
    anchor: Option<Anchor>,
    last_raw: Option<RawTiming>,
    reset_guard: Option<TrackChangeGuard>,
}

impl TimingTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Clears the anchor when the track changes.
    pub(super) fn reset_after_track_change(&mut self) {
        self.anchor = None;
        self.reset_guard = Some(TrackChangeGuard {
            changed_unix: None,
            previous_raw: self.last_raw,
        });
    }

    pub(super) fn observe(&mut self, observation: TimingObservation, now: Instant) -> Timing {
        let raw = observation.raw;
        if let Some(guard) = self.reset_guard.as_mut() {
            if guard.changed_unix.is_none() {
                guard.changed_unix = observation.sampled_unix;
            }
        }
        let anchor = match self.anchor {
            Some(mut anchor) if anchor.raw.same_identity(&raw) => {
                // Duration can arrive or change without moving the clock.
                anchor.raw = raw;
                if self.reset_guard.is_none() {
                    if let (Some(sampled_unix), Some(timestamp)) =
                        (observation.sampled_unix, raw.timestamp)
                    {
                        let expected = raw.elapsed + (sampled_unix - timestamp) * raw.rate;
                        let age = observation
                            .sampled_at
                            .saturating_duration_since(anchor.sampled_at)
                            .as_secs_f64();
                        let anchored = anchor.elapsed_at_sample + anchor.raw.rate * age;
                        let drift = expected - anchored;
                        if drift.is_finite()
                            && drift.abs() > DRIFT_CORRECTION_THRESHOLD
                            && drift.abs() <= DRIFT_CORRECTION_LIMIT
                        {
                            anchor.elapsed_at_sample = expected;
                            anchor.sampled_at = observation.sampled_at;
                        }
                    }
                }
                self.anchor = Some(anchor);
                anchor
            }
            _ => {
                let (stale_raw, stale_timestamp) = self
                    .reset_guard
                    .as_ref()
                    .map(|guard| {
                        let stale_raw = guard
                            .previous_raw
                            .is_some_and(|previous| previous.same_identity(&raw));
                        let stale_timestamp = match (guard.changed_unix, raw.timestamp) {
                            (Some(changed), Some(timestamp)) => {
                                timestamp + TRACK_CHANGE_SLACK_SECONDS < changed
                            }
                            _ => false,
                        };
                        (stale_raw, stale_timestamp)
                    })
                    .unwrap_or((false, false));
                let elapsed_at_sample = if stale_raw {
                    // New metadata arrived before MediaRemote updated its
                    // timing; the old track's tuple would hold a bogus anchor
                    // until the user paused, so start the new track from zero.
                    0.0
                } else if stale_timestamp {
                    // The elapsed value belongs to the new track but the
                    // timestamp is left over from before the change.
                    raw.elapsed
                } else {
                    match (observation.sampled_unix, raw.timestamp) {
                        (Some(sampled_unix), Some(timestamp)) => {
                            let computed = raw.elapsed + (sampled_unix - timestamp) * raw.rate;
                            // A first timestamp from before the current session
                            // can overshoot the track length; keep the elapsed
                            // value MediaRemote gave instead.
                            if raw.duration > 0.0
                                && computed > raw.duration + STALE_TIMESTAMP_OVERFLOW_SECONDS
                            {
                                raw.elapsed
                            } else {
                                computed
                            }
                        }
                        _ => raw.elapsed,
                    }
                };
                if !stale_raw && !stale_timestamp {
                    self.reset_guard = None;
                }
                let anchor = Anchor {
                    raw,
                    elapsed_at_sample,
                    sampled_at: observation.sampled_at,
                };
                self.anchor = Some(anchor);
                anchor
            }
        };

        self.last_raw = Some(raw);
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
    fn track_change_starts_new_anchor_for_identical_raw_zero() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        observe(&mut tracker, raw(0.0, 0.0, 1.0, None), start, None, start);
        let later = start + Duration::from_secs(10);
        let timing = observe(&mut tracker, raw(0.0, 0.0, 1.0, None), later, None, later);
        assert!((timing.elapsed - 10.0).abs() < 1e-9);

        tracker.reset_after_track_change();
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
    fn stale_tuple_after_track_change_starts_from_zero() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(42.0, 200.0, 1.0, Some(1000.0));
        let timing = observe(&mut tracker, old, start, Some(1005.0), start);
        assert_eq!(timing.elapsed, 47.0);

        // Skip: metadata changes but MediaRemote still reports the old tuple.
        let skipped = start + Duration::from_millis(100);
        tracker.reset_after_track_change();
        let timing = observe(&mut tracker, old, skipped, Some(1005.1), skipped);
        assert_eq!(timing.elapsed, 0.0);

        let later = skipped + Duration::from_millis(400);
        let timing = observe(&mut tracker, old, later, Some(1005.5), later);
        assert!((timing.elapsed - 0.4).abs() < 1e-9);
    }

    #[test]
    fn stale_timestamp_after_track_change_is_ignored() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(42.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, old, start, Some(1005.0), start);

        tracker.reset_after_track_change();
        // New elapsed (0) but timestamp is still the old track's.
        let carried = raw(0.0, 220.0, 1.0, Some(1000.0));
        let timing = observe(
            &mut tracker,
            carried,
            start + Duration::from_millis(100),
            Some(1005.1),
            start + Duration::from_millis(100),
        );
        assert_eq!(timing.elapsed, 0.0);

        let later = start + Duration::from_millis(600);
        let timing = observe(&mut tracker, carried, later, Some(1005.6), later);
        assert!((timing.elapsed - 0.5).abs() < 1e-9);
    }

    #[test]
    fn startup_trusts_a_legitimate_old_timestamp_mid_song() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        // Track started 60 s ago out of a 300 s duration.
        let timing = observe(
            &mut tracker,
            raw(0.0, 300.0, 1.0, Some(900.0)),
            start,
            Some(960.0),
            start,
        );
        assert!((timing.elapsed - 60.0).abs() < 1e-9);
    }

    #[test]
    fn startup_ignores_a_timestamp_that_overshoots_the_track() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        // Timestamp is 300 s old but the track is only 100 s long.
        let timing = observe(
            &mut tracker,
            raw(0.0, 100.0, 1.0, Some(1000.0)),
            start,
            Some(1300.0),
            start,
        );
        assert_eq!(timing.elapsed, 0.0);

        let later = start + Duration::from_millis(500);
        let timing = observe(
            &mut tracker,
            raw(0.0, 100.0, 1.0, Some(1000.0)),
            later,
            Some(1300.5),
            later,
        );
        assert!((timing.elapsed - 0.5).abs() < 1e-9);
    }

    #[test]
    fn small_anchor_error_on_unchanged_tuple_self_corrects() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let tuple = raw(10.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, tuple, start, Some(1005.0), start);

        // Wall clock says 16.5 while the anchor extrapolates 15.5.
        let later = start + Duration::from_millis(500);
        let timing = observe(&mut tracker, tuple, later, Some(1006.5), later);
        assert!((timing.elapsed - 16.5).abs() < 1e-9);

        let after = later + Duration::from_millis(500);
        let timing = observe(&mut tracker, tuple, after, Some(1007.0), after);
        assert!((timing.elapsed - 17.0).abs() < 1e-9);
    }

    #[test]
    fn fresh_timestamp_after_track_change_extrapolates_normally() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        tracker.reset_after_track_change();
        let fresh = raw(0.0, 220.0, 1.0, Some(1999.5));
        let timing = observe(&mut tracker, fresh, start, Some(2000.0), start);
        assert!((timing.elapsed - 0.5).abs() < 1e-9);
    }

    #[test]
    fn monotonic_clock_is_available() {
        let first = monotonic_ns();
        let second = monotonic_ns();
        assert!(second >= first);
    }
}

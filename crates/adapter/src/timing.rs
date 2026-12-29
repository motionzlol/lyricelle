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

// bigger drift than this is a wall clock jump, don't touch the anchor
const DRIFT_CORRECTION_LIMIT: f64 = 3.0;
// timestamp pushing us this far past track length is bogus
const STALE_TIMESTAMP_OVERFLOW_SECONDS: f64 = 2.0;
// how far a changed tuple can sit from the old trajectory and still be the same track
const CONTINUITY_TOLERANCE: f64 = 0.05;
// a jump to a playing position this close to zero looks like a new track starting
const TRACK_START_TOLERANCE: f64 = 1.0;

#[derive(Clone, Copy, Debug)]
struct Anchor {
    raw: RawTiming,
    elapsed_at_sample: f64,
    sampled_at: Instant,
}

// tuple from the track that just ended, kept until a fresh one shows up
#[derive(Clone, Copy, Debug)]
struct TrackChangeGuard {
    previous_raw: RawTiming,
    sampled_unix: Option<f64>,
}

/// Keeps one trajectory for an unchanged MediaRemote timing tuple and
/// re-anchors whenever the player reports a new elapsed/rate/timestamp pair.
#[derive(Debug, Default)]
pub(super) struct TimingTracker {
    anchor: Option<Anchor>,
    last_raw: Option<RawTiming>,
    previous_raw: Option<RawTiming>,
    previous_sampled_unix: Option<f64>,
    last_jumped: bool,
    last_sampled_unix: Option<f64>,
    reset_guard: Option<TrackChangeGuard>,
}

impl TimingTracker {
    pub(super) fn new() -> Self {
        Self::default()
    }

    // skip happened: forget the anchor, remember the tuple that was playing
    pub(super) fn reset_after_track_change(&mut self) {
        self.anchor = None;
        // if the last tuple jumped, it was already the next track's timing
        // showing up early; the tuple before it is the stale one to guard
        let (guard_raw, guard_sampled_unix) = if self.last_jumped {
            (self.previous_raw, self.previous_sampled_unix)
        } else {
            (self.last_raw, self.last_sampled_unix)
        };
        self.reset_guard = guard_raw.map(|previous_raw| TrackChangeGuard {
            previous_raw,
            sampled_unix: guard_sampled_unix,
        });
        self.last_jumped = false;
    }

    pub(super) fn observe(&mut self, observation: TimingObservation, now: Instant) -> Timing {
        let raw = observation.raw;
        let mut fresh_after_change = false;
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
                        // small anchor error -> slide it back to wall clock
                        let drift = expected - anchored;
                        if drift.is_finite()
                            && drift != 0.0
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
                // a fresh timestamp after a skip is later than the ended
                // track's, so same or earlier means stale, even if we noticed late
                let (stale_raw, stale_timestamp) = match self.reset_guard.as_ref() {
                    Some(guard) => {
                        let previous = guard.previous_raw;
                        let stale_raw = previous.same_identity(&raw);
                        let stale_timestamp = match (previous.timestamp, raw.timestamp) {
                            (Some(previous_ts), Some(timestamp)) => {
                                timestamp < previous_ts
                                    || (timestamp == previous_ts
                                        && guard
                                            .sampled_unix
                                            .is_some_and(|sampled| timestamp < sampled))
                            }
                            _ => false,
                        };
                        (stale_raw, stale_timestamp)
                    }
                    None => (false, false),
                };
                let elapsed_at_sample = if stale_raw {
                    // new song metadata came in before mediaremote updated
                    // timing; start at 0 instead of anchoring on the old tuple
                    0.0
                } else if stale_timestamp {
                    // elapsed is the new song's but the timestamp is carried over
                    raw.elapsed
                } else {
                    match (observation.sampled_unix, raw.timestamp) {
                        (Some(sampled_unix), Some(timestamp)) => {
                            let computed = raw.elapsed + (sampled_unix - timestamp) * raw.rate;
                            // stale timestamp from an earlier session can shoot
                            // past the track end, trust the elapsed value instead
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
                    fresh_after_change = self.reset_guard.is_some();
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

        if let Some(previous) = self
            .last_raw
            .filter(|previous| !previous.same_identity(&raw))
        {
            // keep the pre-jump baseline across the whole run of early
            // next-track tuples, not just the first one
            if !self.last_jumped {
                self.previous_raw = Some(previous);
                self.previous_sampled_unix = self.last_sampled_unix;
                self.last_jumped = jumped_to_track_start(&previous, &raw);
            }
        }
        if fresh_after_change {
            // this tuple belongs to the track we just switched to, not the
            // next one showing up early
            self.last_jumped = false;
        }
        self.last_raw = Some(raw);
        self.last_sampled_unix = observation.sampled_unix;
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

// does the new tuple's position line up with the previous tuple's trajectory?
fn follows_previous(previous: &RawTiming, next: &RawTiming) -> bool {
    let (Some(previous_ts), Some(next_ts)) = (previous.timestamp, next.timestamp) else {
        return true;
    };
    let expected = previous.elapsed + (next_ts - previous_ts) * previous.rate;
    (next.elapsed - expected).abs() <= CONTINUITY_TOLERANCE
}

// a seek or pause changes the tuple without jumping back to a track start
fn jumped_to_track_start(previous: &RawTiming, next: &RawTiming) -> bool {
    !follows_previous(previous, next) && next.rate > 0.0 && next.elapsed <= TRACK_START_TOLERANCE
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

        // skip: metadata changed, mediaremote still on old tuple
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
        // elapsed 0 but timestamp still from the last song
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
        // mid-song: track started 60s ago, 300s long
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
        // stale ts 300s old but track is only 100s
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

        // wall clock says 16.5, anchor says 15.5
        let later = start + Duration::from_millis(500);
        let timing = observe(&mut tracker, tuple, later, Some(1006.5), later);
        assert!((timing.elapsed - 16.5).abs() < 1e-9);

        let after = later + Duration::from_millis(500);
        let timing = observe(&mut tracker, tuple, after, Some(1007.0), after);
        assert!((timing.elapsed - 17.0).abs() < 1e-9);
    }

    #[test]
    fn fresh_timing_before_metadata_change_keeps_its_elapsed() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(12.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, old, start, Some(1005.0), start);

        // new track's timing shows up while the old metadata is still up
        let early = start + Duration::from_millis(100);
        let fresh = raw(0.0, 220.0, 1.0, Some(1005.0));
        let timing = observe(&mut tracker, fresh, early, Some(1005.1), early);
        assert!((timing.elapsed - 0.1).abs() < 1e-9);

        // next poll catches the metadata change; the fresh tuple is not stale
        tracker.reset_after_track_change();
        let reset_at = start + Duration::from_millis(200);
        let timing = observe(&mut tracker, fresh, reset_at, Some(1005.2), reset_at);
        assert!((timing.elapsed - 0.2).abs() < 1e-9);

        // drift correction still runs on later identical observations
        let later = start + Duration::from_millis(500);
        let timing = observe(&mut tracker, fresh, later, Some(1005.53), later);
        assert!((timing.elapsed - 0.53).abs() < 1e-9);
    }

    #[test]
    fn second_skip_guards_the_track_that_was_playing() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let first = raw(12.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, first, start, Some(1005.0), start);

        tracker.reset_after_track_change();
        let second = raw(0.0, 220.0, 1.0, Some(1010.0));
        let switched = start + Duration::from_millis(100);
        let timing = observe(&mut tracker, second, switched, Some(1010.1), switched);
        assert!((timing.elapsed - 0.1).abs() < 1e-9);

        tracker.reset_after_track_change();
        let skipped = start + Duration::from_secs(30);
        let timing = observe(&mut tracker, second, skipped, Some(1040.0), skipped);
        assert_eq!(timing.elapsed, 0.0);
    }

    #[test]
    fn later_skip_guards_the_tuple_from_the_track_that_just_ended() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let first = raw(12.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, first, start, Some(1005.0), start);

        let second = raw(0.0, 220.0, 1.0, Some(1005.0));
        let early = start + Duration::from_millis(100);
        observe(&mut tracker, second, early, Some(1005.1), early);
        tracker.reset_after_track_change();
        let caught_up = start + Duration::from_millis(200);
        observe(&mut tracker, second, caught_up, Some(1005.2), caught_up);

        // second track finishes and the next metadata arrives before timing
        tracker.reset_after_track_change();
        let skipped = start + Duration::from_secs(30);
        let timing = observe(&mut tracker, second, skipped, Some(1035.2), skipped);
        assert_eq!(timing.elapsed, 0.0);
    }

    #[test]
    fn multiple_early_timing_updates_before_metadata_keep_elapsed() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(12.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, old, start, Some(1005.0), start);

        let first = raw(0.0, 220.0, 1.0, Some(1005.5));
        let first_at = start + Duration::from_secs(1);
        let timing = observe(&mut tracker, first, first_at, Some(1006.0), first_at);
        assert!((timing.elapsed - 0.5).abs() < 1e-9);

        let second = raw(1.0, 220.0, 1.0, Some(1006.5));
        let second_at = start + Duration::from_secs(2);
        observe(&mut tracker, second, second_at, Some(1007.0), second_at);

        tracker.reset_after_track_change();
        let reset_at = start + Duration::from_millis(2100);
        let timing = observe(&mut tracker, second, reset_at, Some(1007.1), reset_at);
        assert!((timing.elapsed - 1.6).abs() < 1e-9);
    }

    #[test]
    fn seek_before_skip_guards_the_carried_seek_tuple() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let playing = raw(10.0, 300.0, 1.0, Some(1000.0));
        observe(&mut tracker, playing, start, Some(1005.0), start);

        let paused = raw(15.0, 300.0, 0.0, Some(1005.0));
        let paused_at = start + Duration::from_millis(100);
        observe(&mut tracker, paused, paused_at, Some(1005.1), paused_at);

        let seeked = raw(60.0, 300.0, 0.0, Some(1006.0));
        let seek_at = start + Duration::from_secs(1);
        let timing = observe(&mut tracker, seeked, seek_at, Some(1006.1), seek_at);
        assert_eq!(timing.elapsed, 60.0);

        tracker.reset_after_track_change();
        let skipped = start + Duration::from_millis(1100);
        let timing = observe(&mut tracker, seeked, skipped, Some(1006.2), skipped);
        assert_eq!(timing.elapsed, 0.0);
    }

    #[test]
    fn rapid_skip_with_equal_timestamp_is_not_treated_as_stale() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(42.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, old, start, Some(1000.0), start);

        tracker.reset_after_track_change();
        let fresh = raw(0.0, 220.0, 1.0, Some(1000.0));
        let observed = start + Duration::from_millis(100);
        let timing = observe(&mut tracker, fresh, observed, Some(1000.1), observed);
        assert!((timing.elapsed - 0.1).abs() < 1e-9);
    }

    #[test]
    fn pause_before_skip_still_guards_the_old_tuple() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let playing = raw(42.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, playing, start, Some(1005.0), start);

        let paused = raw(47.0, 200.0, 0.0, Some(1005.0));
        let pause_at = start + Duration::from_millis(100);
        observe(&mut tracker, paused, pause_at, Some(1005.1), pause_at);

        tracker.reset_after_track_change();
        let skipped = start + Duration::from_millis(200);
        let timing = observe(&mut tracker, paused, skipped, Some(1005.2), skipped);
        assert_eq!(timing.elapsed, 0.0);
    }

    #[test]
    fn sub_hundred_ms_drift_self_corrects() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let tuple = raw(10.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, tuple, start, Some(1005.0), start);

        // wall clock says 15.55, anchor says 15.5
        let later = start + Duration::from_millis(500);
        let timing = observe(&mut tracker, tuple, later, Some(1005.55), later);
        assert!((timing.elapsed - 15.55).abs() < 1e-9);
    }

    #[test]
    fn delayed_track_change_detection_keeps_a_fresh_timestamp() {
        let start = Instant::now();
        let mut tracker = TimingTracker::new();
        let old = raw(12.0, 200.0, 1.0, Some(1000.0));
        observe(&mut tracker, old, start, Some(1005.0), start);

        // skip happened at 1500 but the poll only noticed 2.5s later
        tracker.reset_after_track_change();
        let fresh = raw(0.0, 220.0, 1.0, Some(1500.0));
        let detected = start + Duration::from_millis(2500);
        let timing = observe(&mut tracker, fresh, detected, Some(1502.5), detected);
        assert!((timing.elapsed - 2.5).abs() < 1e-9);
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

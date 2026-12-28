//! Now-playing snapshot extraction and timing sanitization.

use std::ffi::{c_char, CStr};
use std::slice;
use std::sync::Mutex;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::ffi::{c_bool, class, msg, Bool, Id};
use crate::mediaremote::MediaRemote;
use crate::timing::{RawTiming, TimingObservation};

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_ARTWORK_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: String,
    pub(super) artwork: Vec<u8>,
    pub(super) timing: TimingObservation,
}

impl Snapshot {
    /// Whether anything shown in the now-playing block or artwork changed.
    pub(super) fn metadata_differs(&self, other: &Self) -> bool {
        self.title != other.title
            || self.artist != other.artist
            || self.album != other.album
            || self.artwork != other.artwork
    }

    /// Whether the actual track changed. Album or artwork enrichment should
    /// not reset the playback clock.
    pub(super) fn track_differs(&self, other: &Self) -> bool {
        self.title != other.title || self.artist != other.artist
    }
}

pub(super) fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) unsafe fn extract_snapshot(remote: &MediaRemote, info: Id) -> Snapshot {
    // Capture the raw timing and clocks before copying artwork: the tracker
    // advances elapsed monotonically from `sampled_at`, so later copy, pipe,
    // and reader delays are included in the extrapolation.
    let raw = RawTiming {
        elapsed: number_value(info, remote.elapsed_key),
        duration: number_value(info, remote.duration_key),
        rate: number_value(info, remote.playback_rate_key),
        timestamp: date_value(info, remote.timestamp_key),
    };
    let sampled_at = Instant::now();
    let sampled_unix = current_unix_seconds();
    let timing = TimingObservation::new(raw, sampled_at, sampled_unix);

    Snapshot {
        title: string_value(info, remote.title_key),
        artist: string_value(info, remote.artist_key),
        album: string_value(info, remote.album_key),
        artwork: data_value(info, remote.artwork_key),
        timing,
    }
}

fn current_unix_seconds() -> Option<f64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs_f64())
}

unsafe fn string_value(dictionary: Id, key: Id) -> String {
    if key.is_null() {
        return String::new();
    }

    let object = msg!(Id, (Id), dictionary, c"objectForKey:", key);
    if object.is_null() {
        return String::new();
    }

    let is_string = msg!(Bool, (Id), object, c"isKindOfClass:", class(c"NSString"));
    if is_string == c_bool(false) {
        return String::new();
    }

    let utf8: *const c_char = msg!(*const c_char, (), object, c"UTF8String");
    if utf8.is_null() {
        return String::new();
    }

    let bytes = CStr::from_ptr(utf8).to_bytes();
    let kept = &bytes[..bytes.len().min(MAX_TEXT_BYTES)];
    String::from_utf8_lossy(kept).into_owned()
}

unsafe fn data_value(dictionary: Id, key: Id) -> Vec<u8> {
    if key.is_null() {
        return Vec::new();
    }

    let object = msg!(Id, (Id), dictionary, c"objectForKey:", key);
    if object.is_null() {
        return Vec::new();
    }

    let is_data = msg!(Bool, (Id), object, c"isKindOfClass:", class(c"NSData"));
    if is_data == c_bool(false) {
        return Vec::new();
    }

    let length: usize = msg!(usize, (), object, c"length");
    if length == 0 || length > MAX_ARTWORK_BYTES {
        return Vec::new();
    }

    let bytes: *const u8 = msg!(*const u8, (), object, c"bytes");
    if bytes.is_null() {
        return Vec::new();
    }

    slice::from_raw_parts(bytes, length).to_vec()
}

unsafe fn number_value(dictionary: Id, key: Option<Id>) -> f64 {
    let Some(key) = key else {
        return 0.0;
    };

    let object = msg!(Id, (Id), dictionary, c"objectForKey:", key);
    if object.is_null() {
        return 0.0;
    }

    let is_number = msg!(Bool, (Id), object, c"isKindOfClass:", class(c"NSNumber"));
    if is_number == c_bool(false) {
        return 0.0;
    }

    msg!(f64, (), object, c"doubleValue")
}

/// Reads an `NSDate` (or numeric) value as Unix epoch seconds.
unsafe fn date_value(dictionary: Id, key: Option<Id>) -> Option<f64> {
    let key = key?;
    let object = msg!(Id, (Id), dictionary, c"objectForKey:", key);
    if object.is_null() {
        return None;
    }

    let is_date = msg!(Bool, (Id), object, c"isKindOfClass:", class(c"NSDate"));
    let value = if is_date != c_bool(false) {
        msg!(f64, (), object, c"timeIntervalSince1970")
    } else {
        let is_number = msg!(Bool, (Id), object, c"isKindOfClass:", class(c"NSNumber"));
        if is_number == c_bool(false) {
            return None;
        }
        msg!(f64, (), object, c"doubleValue")
    };
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timing::{RawTiming, TimingObservation};
    use std::time::Instant;

    fn observation(elapsed: f64) -> TimingObservation {
        TimingObservation::new(
            RawTiming {
                elapsed,
                duration: 100.0,
                rate: 1.0,
                timestamp: Some(1_000.0),
            },
            Instant::now(),
            Some(1_000.0),
        )
    }

    #[test]
    fn metadata_change_ignores_timing_progress() {
        let a = Snapshot {
            title: "Song".into(),
            timing: observation(1.0),
            ..Snapshot::default()
        };
        let b = Snapshot {
            timing: observation(2.0),
            ..a.clone()
        };
        assert!(!a.metadata_differs(&b));
        assert!(!a.track_differs(&b));
        let c = Snapshot {
            title: "Other".into(),
            ..b
        };
        assert!(a.metadata_differs(&c));
        assert!(a.track_differs(&c));
    }

    #[test]
    fn artwork_update_is_metadata_change_not_track_change() {
        let a = Snapshot {
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            ..Snapshot::default()
        };
        let artwork = Snapshot {
            artwork: vec![1, 2, 3],
            ..a.clone()
        };
        assert!(a.metadata_differs(&artwork));
        assert!(!a.track_differs(&artwork));

        let album = Snapshot {
            album: "Deluxe".into(),
            ..a.clone()
        };
        assert!(a.metadata_differs(&album));
        assert!(!a.track_differs(&album));

        let artist = Snapshot {
            artist: "Other".into(),
            ..a.clone()
        };
        assert!(a.metadata_differs(&artist));
        assert!(a.track_differs(&artist));
    }
}

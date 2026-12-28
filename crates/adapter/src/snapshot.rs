//! Now-playing snapshot extraction and timing sanitization.

use std::ffi::{c_char, CStr};
use std::slice;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::ffi::{c_bool, class, msg, Bool, Id};
use crate::mediaremote::MediaRemote;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_ARTWORK_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct Snapshot {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: String,
    pub(super) artwork: Vec<u8>,
    pub(super) timing: Timing,
}

impl Snapshot {
    pub(super) fn metadata_differs(&self, other: &Self) -> bool {
        self.title != other.title
            || self.artist != other.artist
            || self.album != other.album
            || self.artwork != other.artwork
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Timing {
    pub(super) elapsed: f64,
    pub(super) duration: f64,
    pub(super) rate: f64,
}

impl Timing {
    pub(super) fn sanitized(mut self) -> Self {
        self.elapsed = sanitize_non_negative(self.elapsed);
        self.duration = sanitize_non_negative(self.duration);
        self.rate = if self.rate.is_finite() {
            self.rate.clamp(0.0, 16.0)
        } else {
            0.0
        };
        self
    }
}

pub(super) fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn sanitize_non_negative(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

pub(super) unsafe fn extract_snapshot(remote: &MediaRemote, info: Id) -> Snapshot {
    let mut timing = Timing {
        elapsed: number_value(info, remote.elapsed_key),
        duration: number_value(info, remote.duration_key),
        rate: number_value(info, remote.playback_rate_key),
    }
    .sanitized();

    // The elapsed value corresponds to the stored timestamp; advance it to now.
    if let (Some(timestamp), Some(now)) = (
        date_value(info, remote.timestamp_key),
        current_unix_seconds(),
    ) {
        let delta = (now - timestamp).max(0.0);
        timing.elapsed += delta * timing.rate;
        if timing.duration > 0.0 {
            timing.elapsed = timing.elapsed.min(timing.duration);
        }
    }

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

    #[test]
    fn timing_sanitizes_bad_numbers() {
        let timing = Timing {
            elapsed: f64::NAN,
            duration: -5.0,
            rate: f64::INFINITY,
        }
        .sanitized();
        assert_eq!(
            timing,
            Timing {
                elapsed: 0.0,
                duration: 0.0,
                rate: 0.0,
            }
        );
    }

    #[test]
    fn metadata_change_ignores_timing_progress() {
        let a = Snapshot {
            title: "Song".into(),
            timing: Timing {
                elapsed: 1.0,
                duration: 100.0,
                rate: 1.0,
            },
            ..Snapshot::default()
        };
        let b = Snapshot {
            timing: Timing {
                elapsed: 2.0,
                ..a.timing
            },
            ..a.clone()
        };
        assert!(!a.metadata_differs(&b));
        let c = Snapshot {
            title: "Other".into(),
            ..b
        };
        assert!(a.metadata_differs(&c));
    }
}

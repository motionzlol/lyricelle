//! A tiny dylib that reads the system-wide Now Playing dictionary.
//!
//! Since macOS 15.4, `mediaremoted` rejects MediaRemote queries from
//! non-entitled apps. `/usr/bin/perl` carries the entitlement, so Lyricelle
//! loads this library inside Perl and reads frames from its stdout.
//!
//! The exported entry points are plain C functions meant to be installed as
//! Perl XSUBs with `DynaLoader::dl_install_xsub`:
//!
//! - `lyricelle_adapter_get`    writes the current metadata + timing frames and
//!   returns.
//! - `lyricelle_adapter_stream` writes metadata whenever the track changes and
//!   timing whenever playback position/rate changes, and never returns (until
//!   stdout closes). While streaming it also accepts single-letter playback
//!   commands on stdin (`P` previous, `T` toggle play/pause, `N` next).
//!
//! Frame formats (little-endian):
//!
//! ```text
//! "LYRICE01" | title_len:u32 | artist_len:u32 | album_len:u32 | art_len:u32
//! title_utf8 | artist_utf8 | album_utf8 | artwork_bytes
//!
//! "LYRITM01" | elapsed:f64 | duration:f64 | rate:f64
//! ```
//!
//! An empty track is encoded with all four lengths set to zero. Timing values
//! are seconds; rate is 1.0 while playing and 0.0 while paused. Timing frames
//! are tiny and separate from the artwork-bearing metadata frames.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod commands;
mod ffi;
mod mediaremote;
mod protocol;
mod snapshot;

use std::io;
use std::time::{Duration, Instant};

use commands::spawn_command_reader;
use mediaremote::{media_remote, query_inbox, query_snapshot};
use protocol::{timing_needs_update, write_metadata_frame, write_timing_frame};
use snapshot::{Snapshot, Timing};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Writes the current metadata and timing frames once and returns.
///
/// # Safety
/// Called from Perl as an XSUB with no arguments; stdout must be writable.
#[no_mangle]
pub unsafe extern "C" fn lyricelle_adapter_get() {
    let Some(inbox) = query_inbox() else {
        return;
    };
    if media_remote().is_none() {
        eprintln!("lyricelle adapter: MediaRemote is unavailable");
        return;
    }

    let snapshot = query_snapshot(inbox).unwrap_or_default();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = write_metadata_frame(&mut out, &snapshot);
    let _ = write_timing_frame(&mut out, &snapshot.timing);
}

/// Streams metadata and timing frames until stdout closes, and sends playback
/// commands read from stdin.
///
/// # Safety
/// Called from Perl as an XSUB with no arguments.
#[no_mangle]
pub unsafe extern "C" fn lyricelle_adapter_stream() {
    let Some(inbox) = query_inbox() else {
        return;
    };
    if media_remote().is_none() {
        eprintln!("lyricelle adapter: MediaRemote is unavailable");
        return;
    }

    spawn_command_reader();

    let stdout = io::stdout();
    let mut last_metadata: Option<Snapshot> = None;
    let mut last_timing: Option<(Timing, Instant)> = None;

    loop {
        let Some(snapshot) = query_snapshot(inbox) else {
            // A slow reply timed out; keep the previous snapshot rather than
            // emitting an empty track that clears playback and lyrics.
            std::thread::sleep(POLL_INTERVAL);
            continue;
        };
        let metadata_changed = last_metadata
            .as_ref()
            .is_none_or(|previous| previous.metadata_differs(&snapshot));
        let now = Instant::now();

        if metadata_changed {
            let mut out = stdout.lock();
            if write_metadata_frame(&mut out, &snapshot).is_err()
                || write_timing_frame(&mut out, &snapshot.timing).is_err()
            {
                return;
            }
            drop(out);
            last_metadata = Some(snapshot.clone());
            last_timing = Some((snapshot.timing, now));
        } else if let Some((previous, previous_at)) = last_timing {
            let predicted_elapsed =
                previous.elapsed + previous.rate * previous_at.elapsed().as_secs_f64();
            if timing_needs_update(previous, predicted_elapsed, &snapshot.timing) {
                let mut out = stdout.lock();
                if write_timing_frame(&mut out, &snapshot.timing).is_err() {
                    return;
                }
                drop(out);
                last_timing = Some((snapshot.timing, now));
            }
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

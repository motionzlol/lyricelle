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
//! - `lyricelle_adapter_stream` writes metadata whenever it changes and a
//!   timing frame on every poll, and never returns (until stdout closes). While
//!   streaming it also accepts single-letter playback commands on stdin
//!   (`P` previous, `T` toggle play/pause, `N` next).
//!
//! Frame formats (little-endian):
//!
//! ```text
//! "LYRICE01" | title_len:u32 | artist_len:u32 | album_len:u32 | art_len:u32
//! title_utf8 | artist_utf8 | album_utf8 | artwork_bytes
//!
//! "LYRITM02" | elapsed:f64 | duration:f64 | rate:f64 | captured_monotonic_ns:u64
//! ```
//!
//! An empty track is encoded with all four lengths set to zero. Timing values
//! are seconds; rate is 1.0 while playing and 0.0 while paused.
//! `captured_monotonic_ns` is the shared uptime clock (`CLOCK_UPTIME_RAW`)
//! instant at which `elapsed` was computed, letting the app subtract transport
//! delay. Timing frames are tiny and separate from the artwork-bearing metadata
//! frames.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod commands;
mod ffi;
mod mediaremote;
mod protocol;
mod snapshot;
mod timing;

use std::io;
use std::time::{Duration, Instant};

use commands::spawn_command_reader;
use mediaremote::{media_remote, query_inbox, query_snapshot};
use protocol::{write_metadata_frame, write_timing_frame};
use snapshot::Snapshot;
use timing::{monotonic_ns, TimingTracker};

const POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Writes the current metadata and timing frames once and returns.
///
/// # Safety
/// Called from Perl as an XSUB with no arguments; stdout must be writable.
#[no_mangle]
pub unsafe extern "C" fn lyricelle_adapter_get() {
    let inbox = query_inbox();
    if media_remote().is_none() {
        eprintln!("lyricelle adapter: MediaRemote is unavailable");
        return;
    }

    let snapshot = query_snapshot(inbox).unwrap_or_default();
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = write_metadata_frame(&mut out, &snapshot);
    let mut tracker = TimingTracker::new();
    let written_at = Instant::now();
    let timing = tracker.observe(snapshot.timing, written_at);
    let _ = write_timing_frame(&mut out, &timing, monotonic_ns());
}

/// Streams metadata and timing frames until stdout closes, and sends playback
/// commands read from stdin.
///
/// # Safety
/// Called from Perl as an XSUB with no arguments.
#[no_mangle]
pub unsafe extern "C" fn lyricelle_adapter_stream() {
    let inbox = query_inbox();
    if media_remote().is_none() {
        eprintln!("lyricelle adapter: MediaRemote is unavailable");
        return;
    }

    spawn_command_reader();

    let stdout = io::stdout();
    let mut last_metadata: Option<Snapshot> = None;
    let mut tracker = TimingTracker::new();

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
        let track_changed = last_metadata
            .as_ref()
            .is_none_or(|previous| previous.track_differs(&snapshot));
        if track_changed {
            tracker.reset();
        }

        let mut out = stdout.lock();
        if metadata_changed && write_metadata_frame(&mut out, &snapshot).is_err() {
            return;
        }
        // Sample timing after any blocking metadata write so adapter-side copy
        // and pipe time are part of the tracker's monotonic advancement.
        let written_at = Instant::now();
        let timing = tracker.observe(snapshot.timing, written_at);
        let captured_monotonic_ns = monotonic_ns();
        if write_timing_frame(&mut out, &timing, captured_monotonic_ns).is_err() {
            return;
        }
        drop(out);

        if metadata_changed {
            last_metadata = Some(snapshot);
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

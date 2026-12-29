//! Now-playing bridge.
//!
//! A helper dylib (`crates/adapter`) runs inside `/usr/bin/perl`, which carries
//! the entitlement needed to query MediaRemote. It streams metadata and timing
//! frames on stdout; a reader thread parses them into pending slots for the
//! main-thread timer. Playback commands go back as single bytes on stdin.

mod frames;

use std::ffi::c_int;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::config::APP_NAME;
use crate::sync::lock_or_recover;

use frames::{read_message, Incoming};

// `CLOCK_UPTIME_RAW` from `<time.h>`: the monotonic clock shared with the
// adapter and Rust's `Instant` on macOS.
const CLOCK_UPTIME_RAW: c_int = 8;

extern "C" {
    fn clock_gettime_nsec_np(clock_id: c_int) -> u64;
}

fn monotonic_ns() -> u64 {
    // SAFETY: CLOCK_UPTIME_RAW is a valid clock identifier on macOS.
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}

const PERL_LOADER: &str = r#"my $lib = shift @ARGV; my $h = DynaLoader::dl_load_file($lib, 0) or die "lyricelle: cannot load adapter $lib\n"; my $s = DynaLoader::dl_find_symbol($h, "lyricelle_adapter_stream") or die "lyricelle: adapter is missing lyricelle_adapter_stream\n"; DynaLoader::dl_install_xsub("main::lyricelle_adapter_stream", $s); lyricelle_adapter_stream();"#;

/// A playback command forwarded to the now-playing helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaCommand {
    Previous,
    TogglePlayPause,
    Next,
}

impl MediaCommand {
    /// Single-byte wire encoding understood by `crates/adapter`.
    pub(crate) fn wire_byte(self) -> u8 {
        match self {
            Self::Previous => b'P',
            Self::TogglePlayPause => b'T',
            Self::Next => b'N',
        }
    }
}

/// Playback position at the moment the helper answered its query.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PlaybackTiming {
    /// Elapsed seconds when this sample was captured.
    pub(crate) elapsed: f64,
    /// Total track length in seconds; zero when unknown.
    pub(crate) duration: f64,
    /// 1.0 while playing, 0.0 while paused.
    pub(crate) rate: f64,
}

/// A timing frame and the transport delay between capture and receipt.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TimingSample {
    pub(crate) timing: PlaybackTiming,
    /// Instant the reader thread received the frame.
    pub(crate) observed_at: Instant,
    /// Monotonic time the frame spent in transit from the adapter.
    pub(crate) transit: Duration,
}

/// Newest helper values waiting for the main-thread timer.
#[derive(Debug, Default)]
pub(crate) struct PendingUpdate {
    pub(crate) track: Option<Track>,
    pub(crate) timing: Option<TimingSample>,
}

struct Helper {
    child: Child,
    stdin: ChildStdin,
}

/// The currently playing track, as reported by MediaRemote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Track {
    pub(crate) title: String,
    pub(crate) artist: String,
    pub(crate) album: String,
    /// Raw image bytes (usually JPEG) from the now-playing dictionary.
    pub(crate) artwork: Vec<u8>,
}

static HELPER: Mutex<Option<Helper>> = Mutex::new(None);
/// Paired metadata + timing from the newest completed adapter poll.
static PENDING: Mutex<Option<PendingUpdate>> = Mutex::new(None);

/// Starts the now-playing helper and its reader thread, replacing any previous
/// helper.
pub(crate) fn start() -> Result<(), String> {
    stop();

    let adapter = adapter_path()
        .ok_or_else(|| "now-playing adapter not found (run scripts/build-app.sh)".to_owned())?;

    let mut child = Command::new("/usr/bin/perl")
        .arg("-MDynaLoader")
        .arg("-e")
        .arg(PERL_LOADER)
        .arg(&adapter)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|error| format!("could not start the now-playing helper: {error}"))?;

    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the now-playing helper has no stdout pipe".into());
    };
    let Some(stdin) = child.stdin.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("the now-playing helper has no stdin pipe".into());
    };

    *lock_or_recover(&HELPER) = Some(Helper { child, stdin });

    if let Err(error) = thread::Builder::new()
        .name("now-playing".to_owned())
        .spawn(move || read_loop(stdout))
    {
        stop();
        return Err(format!("could not start the now-playing reader: {error}"));
    }

    Ok(())
}

/// Takes the newest paired metadata and timing frames that arrived since the
/// last call.
pub(crate) fn take_update() -> PendingUpdate {
    lock_or_recover(&PENDING).take().unwrap_or_default()
}

/// Forwards a playback command to the helper. Returns `false` when the helper
/// is not running or its stdin pipe has closed.
pub(crate) fn send_command(command: MediaCommand) -> bool {
    let mut guard = lock_or_recover(&HELPER);
    let Some(helper) = guard.as_mut() else {
        return false;
    };
    helper
        .stdin
        .write_all(&[command.wire_byte()])
        .and_then(|()| helper.stdin.flush())
        .is_ok()
}

/// Kills the helper process and clears pending updates. Idempotent.
pub(crate) fn stop() {
    let child = lock_or_recover(&HELPER).take();

    if let Some(mut helper) = child {
        let _ = helper.child.kill();
        let _ = helper.child.wait();
    }

    *lock_or_recover(&PENDING) = None;
}

/// Finds the adapter next to a development binary or inside the app bundle.
fn adapter_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("LYRICELLE_ADAPTER_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }

    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;

    if let Some(contents) = directory.parent() {
        let bundled = contents
            .join("Resources")
            .join("liblyricelle_adapter.dylib");
        if bundled.is_file() {
            return Some(bundled);
        }
    }

    let sibling = directory.join("liblyricelle_adapter.dylib");
    sibling.is_file().then_some(sibling)
}

fn transit_duration(captured_ns: u64, received_ns: u64) -> Duration {
    if captured_ns == 0 {
        return Duration::ZERO;
    }
    Duration::from_nanos(received_ns.saturating_sub(captured_ns))
}

fn read_loop(mut stdout: impl Read) {
    // Metadata frames are held until the poll's timing frame arrives, so a
    // new track is never published with the previous poll's timing.
    let mut staged_track: Option<Track> = None;
    loop {
        match read_message(&mut stdout) {
            Ok(Some(Incoming::Track(track))) => {
                staged_track = Some(track);
            }
            Ok(Some(Incoming::Timing(frame))) => {
                let observed_at = Instant::now();
                let received_ns = monotonic_ns();
                let transit = transit_duration(frame.captured_monotonic_ns, received_ns);
                let sample = TimingSample {
                    timing: frame.timing,
                    observed_at,
                    transit,
                };
                let mut guard = lock_or_recover(&PENDING);
                let pending = guard.get_or_insert_with(PendingUpdate::default);
                if let Some(track) = staged_track.take() {
                    pending.track = Some(track);
                }
                pending.timing = Some(sample);
            }
            Ok(None) => break,
            Err(error) => {
                eprintln!("{APP_NAME}: now-playing helper: {error}");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{monotonic_ns, read_loop, take_update, transit_duration, PENDING};
    use crate::sync::lock_or_recover;
    use std::io::Cursor;
    use std::time::Duration;

    fn track_frame(title: &str) -> Vec<u8> {
        let mut frame = b"LYRICE01".to_vec();
        for length in [title.len() as u32, 0, 0, 0] {
            frame.extend_from_slice(&length.to_le_bytes());
        }
        frame.extend_from_slice(title.as_bytes());
        frame
    }

    fn timing_frame(elapsed: f64, captured_ns: u64) -> Vec<u8> {
        let mut frame = b"LYRITM02".to_vec();
        for value in [elapsed, 200.0, 1.0] {
            frame.extend_from_slice(&value.to_le_bytes());
        }
        frame.extend_from_slice(&captured_ns.to_le_bytes());
        frame
    }

    #[test]
    fn metadata_is_published_only_with_the_same_polls_timing() {
        *lock_or_recover(&PENDING) = None;
        let mut stream = track_frame("Old");
        stream.extend_from_slice(&timing_frame(1.0, monotonic_ns()));
        // A metadata frame with no timing frame after it stays staged.
        stream.extend_from_slice(&track_frame("Dangling"));
        read_loop(Cursor::new(stream));

        let update = take_update();
        assert_eq!(update.track.unwrap().title, "Old");
        assert_eq!(update.timing.unwrap().timing.elapsed, 1.0);

        let empty = take_update();
        assert!(empty.track.is_none());
        assert!(empty.timing.is_none());
    }

    #[test]
    fn measures_and_saturates_frame_transit() {
        assert_eq!(
            transit_duration(1_000_000_000, 1_040_000_000),
            Duration::from_millis(40)
        );
        assert_eq!(
            transit_duration(1_000_000_000, 1_000_000_000),
            Duration::ZERO
        );
        assert_eq!(transit_duration(0, 1_040_000_000), Duration::ZERO);
        assert_eq!(
            transit_duration(2_000_000_000, 1_000_000_000),
            Duration::ZERO
        );
    }

    #[test]
    fn monotonic_clock_is_available() {
        let first = monotonic_ns();
        let second = monotonic_ns();
        assert!(second >= first);
    }
}

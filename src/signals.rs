//! POSIX signal handling that is safe for a Cocoa run loop.
//!
//! The signal handler only flips atomics (async-signal-safe). The app delegate
//! polls them from a main-thread timer and performs the AppKit work there.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicBool, Ordering};

const SIGHUP: c_int = 1;
const SIGINT: c_int = 2;
const SIGTERM: c_int = 15;
const SIGUSR1: c_int = 30;
const SIGUSR2: c_int = 31;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static OPEN_REQUESTED: AtomicBool = AtomicBool::new(false);
static CLOSE_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" {
    fn signal(sig: c_int, handler: Option<unsafe extern "C" fn(c_int)>) -> *mut c_void;
}

unsafe extern "C" fn handle_signal(sig: c_int) {
    match sig {
        SIGHUP | SIGINT | SIGTERM => STOP_REQUESTED.store(true, Ordering::Relaxed),
        SIGUSR1 => OPEN_REQUESTED.store(true, Ordering::Relaxed),
        SIGUSR2 => CLOSE_REQUESTED.store(true, Ordering::Relaxed),
        _ => {}
    }
}

/// Installs the app's signal handlers.
pub(crate) fn install() {
    unsafe {
        signal(SIGHUP, Some(handle_signal));
        signal(SIGINT, Some(handle_signal));
        signal(SIGTERM, Some(handle_signal));
        signal(SIGUSR1, Some(handle_signal));
        signal(SIGUSR2, Some(handle_signal));
    }
}

pub(crate) fn take_stop_request() -> bool {
    STOP_REQUESTED.swap(false, Ordering::Relaxed)
}

pub(crate) fn take_open_request() -> bool {
    OPEN_REQUESTED.swap(false, Ordering::Relaxed)
}

pub(crate) fn take_close_request() -> bool {
    CLOSE_REQUESTED.swap(false, Ordering::Relaxed)
}

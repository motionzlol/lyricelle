//! Keeps the Touch Bar awake while the bar is presented.
//!
//! The Touch Bar dims and then switches off after roughly 30-75 seconds without
//! input. While the Lyricelle bar is on screen we hold a display-sleep power
//! assertion and periodically declare user activity, which resets the idle
//! timer the Touch Bar follows. Both are released when the bar is minimized or
//! dismissed so normal sleep resumes.

use std::ffi::c_void;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::objc::{self, msg};
use crate::sync::lock_or_recover;

const ACTIVITY_REFRESH: Duration = Duration::from_secs(15);
const ASSERTION_LEVEL_ON: u32 = 255;
const USER_ACTIVE_LOCAL: u32 = 0;
const ASSERTION_NAME: &str = "Lyricelle keeps the Touch Bar awake";
const DISPLAY_ASSERTION_TYPE: &str = "PreventUserIdleDisplaySleep";

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: *const c_void,
        level: u32,
        assertion_name: *const c_void,
        assertion_id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(assertion_id: u32) -> i32;
    fn IOPMAssertionDeclareUserActivity(
        assertion_name: *const c_void,
        user_type: u32,
        assertion_id: *mut u32,
    ) -> i32;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

#[derive(Default)]
struct Awake {
    active: bool,
    display_assertion: u32,
    activity_assertion: u32,
    last_declared: Option<Instant>,
}

static AWAKE: Mutex<Awake> = Mutex::new(Awake {
    active: false,
    display_assertion: 0,
    activity_assertion: 0,
    last_declared: None,
});

/// Starts holding the Touch Bar awake. Idempotent while already active.
pub(super) fn start() {
    let mut awake = lock_or_recover(&AWAKE);
    awake.active = true;
    if awake.display_assertion == 0 {
        let mut id = 0;
        let status = unsafe {
            with_cf_string(DISPLAY_ASSERTION_TYPE, |kind| {
                with_cf_string(ASSERTION_NAME, |name| {
                    IOPMAssertionCreateWithName(kind, ASSERTION_LEVEL_ON, name, &mut id)
                })
            })
        };
        if status == 0 {
            awake.display_assertion = id;
        }
    }
    declare_activity(&mut awake);
}

/// Refreshes user activity when the refresh interval has elapsed. Called from
/// the 0.1 s main-loop tick.
pub(super) fn tick() {
    let mut awake = lock_or_recover(&AWAKE);
    if !awake.active || !refresh_due(awake.last_declared, Instant::now()) {
        return;
    }
    // Declaring activity wakes a sleeping display, so leave manual display
    // sleep alone and resume refreshing when the display comes back.
    if unsafe { CGDisplayIsAsleep(CGMainDisplayID()) } != 0 {
        return;
    }
    declare_activity(&mut awake);
}

/// Releases the assertions and lets normal sleep resume.
pub(super) fn stop() {
    let mut awake = lock_or_recover(&AWAKE);
    if awake.display_assertion != 0 {
        unsafe {
            IOPMAssertionRelease(awake.display_assertion);
        }
    }
    if awake.activity_assertion != 0 {
        unsafe {
            IOPMAssertionRelease(awake.activity_assertion);
        }
    }
    *awake = Awake::default();
}

fn refresh_due(last_declared: Option<Instant>, now: Instant) -> bool {
    last_declared.is_none_or(|at| now.saturating_duration_since(at) >= ACTIVITY_REFRESH)
}

fn declare_activity(awake: &mut Awake) {
    let mut id = awake.activity_assertion;
    let status = unsafe {
        with_cf_string(ASSERTION_NAME, |name| {
            IOPMAssertionDeclareUserActivity(name, USER_ACTIVE_LOCAL, &mut id)
        })
    };
    if status == 0 {
        awake.activity_assertion = id;
    }
    awake.last_declared = Some(Instant::now());
}

/// Passes `text` to `call` as a toll-free bridged `CFStringRef`, then releases it.
unsafe fn with_cf_string(text: &str, call: impl FnOnce(*const c_void) -> i32) -> i32 {
    let string = objc::nsstring(text);
    let status = call(string as *const c_void);
    msg!((), (), string, c"release");
    status
}

#[cfg(test)]
mod tests {
    use super::{refresh_due, ACTIVITY_REFRESH};
    use std::time::{Duration, Instant};

    #[test]
    fn refreshes_activity_on_the_fixed_interval() {
        let start = Instant::now();
        assert!(refresh_due(None, start));
        assert!(!refresh_due(Some(start), start + Duration::from_secs(5)));
        assert!(refresh_due(Some(start), start + ACTIVITY_REFRESH));
        assert!(refresh_due(
            Some(start),
            start + ACTIVITY_REFRESH + Duration::from_secs(1)
        ));
    }
}

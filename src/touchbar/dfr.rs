//! Keeps the Apple Silicon Touch Bar from dimming or switching off.
//!
//! On Apple Silicon the Touch Bar is not a USB HID backlight. TouchBarServer
//! drives its idle ladder (1 = normal, 2 = dim, 4 = low-power off) through
//! `DFRBrightness.framework`'s `DFRBrightnessClient`. While the bar should stay
//! awake we read `getDimmingStep` and, if the system has moved past normal,
//! put it back with `dimToStep:1 withPeriod:0` (and `turnOn` for the off step).

use std::ffi::{c_int, CStr};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::objc::{self, bool_from_c, class, instance_method_imp, msg, sel, Bool, Id, Imp, Sel};

const RTLD_NOW: c_int = 2;
const DFR_BRIGHTNESS_PATH: &CStr =
    c"/System/Library/PrivateFrameworks/DFRBrightness.framework/DFRBrightness";
const DFR_BRIGHTNESS_VERSIONED_PATH: &CStr =
    c"/System/Library/PrivateFrameworks/DFRBrightness.framework/Versions/A/DFRBrightness";

const STEP_NORMAL: i64 = 1;
const STEP_OFF: i64 = 4;
const CHECK_INTERVAL: Duration = Duration::from_millis(250);
const MAX_RESTORE_FAILURES: u32 = 8;

type GetDisplayIdFn = unsafe extern "C" fn(Id, Sel) -> c_int;
type GetStepFn = unsafe extern "C" fn(Id, Sel) -> i64;
type DimToStepFn = unsafe extern "C" fn(Id, Sel, i64, f32) -> Bool;
type TurnOnFn = unsafe extern "C" fn(Id, Sel) -> Bool;

#[derive(Clone, Copy)]
struct DfrApi {
    client_class: Id,
    get_display_id: GetDisplayIdFn,
    get_dimming_step: GetStepFn,
    dim_to_step: DimToStepFn,
    turn_on: Option<TurnOnFn>,
}

// The class and IMPs are immutable framework pointers, safe to cache globally.
unsafe impl Send for DfrApi {}
unsafe impl Sync for DfrApi {}

impl DfrApi {
    unsafe fn load() -> Option<Self> {
        let mut handle = objc::dlopen(DFR_BRIGHTNESS_PATH.as_ptr(), RTLD_NOW);
        if handle.is_null() {
            handle = objc::dlopen(DFR_BRIGHTNESS_VERSIONED_PATH.as_ptr(), RTLD_NOW);
        }
        if handle.is_null() {
            return None;
        }
        let client_class = class(c"DFRBrightnessClient");
        if client_class.is_null() {
            return None;
        }
        let get_display_id = std::mem::transmute::<Imp, GetDisplayIdFn>(instance_method_imp(
            client_class,
            c"getDFRDisplayID",
        )?);
        let get_dimming_step = std::mem::transmute::<Imp, GetStepFn>(instance_method_imp(
            client_class,
            c"getDimmingStep",
        )?);
        let dim_to_step = std::mem::transmute::<Imp, DimToStepFn>(instance_method_imp(
            client_class,
            c"dimToStep:withPeriod:",
        )?);
        let turn_on = instance_method_imp(client_class, c"turnOn")
            .map(|imp| std::mem::transmute::<Imp, TurnOnFn>(imp));
        Some(Self {
            client_class,
            get_display_id,
            get_dimming_step,
            dim_to_step,
            turn_on,
        })
    }
}

fn api() -> Option<DfrApi> {
    static API: OnceLock<Option<DfrApi>> = OnceLock::new();
    *API.get_or_init(|| unsafe { DfrApi::load() })
}

/// An open `DFRBrightnessClient` bound to the Touch Bar display.
pub(super) struct DfrBrightness {
    api: DfrApi,
    client: Id,
    last_check: Option<Instant>,
    failures: u32,
}

// The client handle is only used from the main thread while `AWAKE` is held.
unsafe impl Send for DfrBrightness {}

impl DfrBrightness {
    /// Opens a client if this Mac exposes a DFR Touch Bar display (Apple
    /// Silicon models do; Intel/T2 models use the HID backlight instead).
    pub(super) fn open() -> Option<Self> {
        let api = api()?;
        let client = unsafe { new_client(api) };
        if client.is_null() {
            return None;
        }
        let display_id = unsafe { (api.get_display_id)(client, sel(c"getDFRDisplayID")) };
        if display_id <= 0 {
            msg!((), (), client, c"release");
            return None;
        }
        Some(Self {
            api,
            client,
            last_check: None,
            failures: 0,
        })
    }

    /// Checks the dimming step at most four times a second and restores normal
    /// brightness when the system has dimmed or switched off the Touch Bar.
    /// Returns false after repeated failures so the caller can reopen the client.
    pub(super) fn keep_awake(&mut self, now: Instant) -> bool {
        if self
            .last_check
            .is_some_and(|at| now.saturating_duration_since(at) < CHECK_INTERVAL)
        {
            return true;
        }
        self.last_check = Some(now);
        let step = unsafe { (self.api.get_dimming_step)(self.client, sel(c"getDimmingStep")) };
        if step == STEP_NORMAL {
            self.failures = 0;
            return true;
        }
        if !needs_restore(step) {
            self.failures += 1;
            return self.failures < MAX_RESTORE_FAILURES;
        }
        let ok = unsafe {
            let turned_on = if step >= STEP_OFF {
                self.api
                    .turn_on
                    .is_none_or(|turn_on| bool_from_c((turn_on)(self.client, sel(c"turnOn"))))
            } else {
                true
            };
            let dimmed = bool_from_c((self.api.dim_to_step)(
                self.client,
                sel(c"dimToStep:withPeriod:"),
                STEP_NORMAL,
                0.0,
            ));
            turned_on && dimmed
        };
        if ok {
            self.failures = 0;
            true
        } else {
            self.failures += 1;
            self.failures < MAX_RESTORE_FAILURES
        }
    }
}

impl Drop for DfrBrightness {
    fn drop(&mut self) {
        msg!((), (), self.client, c"release");
    }
}

unsafe fn new_client(api: DfrApi) -> Id {
    let allocated = msg!(Id, (), api.client_class, c"alloc");
    if allocated.is_null() {
        return allocated;
    }
    msg!(Id, (), allocated, c"init")
}

fn needs_restore(step: i64) -> bool {
    step > STEP_NORMAL
}

#[cfg(test)]
mod tests {
    use super::{needs_restore, STEP_NORMAL, STEP_OFF};

    #[test]
    fn only_dimmed_or_off_steps_need_restore() {
        assert!(!needs_restore(0));
        assert!(!needs_restore(-1));
        assert!(!needs_restore(STEP_NORMAL));
        assert!(needs_restore(2));
        assert!(needs_restore(3));
        assert!(needs_restore(STEP_OFF));
    }
}

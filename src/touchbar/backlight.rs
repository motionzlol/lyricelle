//! Keeps the Touch Bar backlight from dimming or switching off.
//!
//! On Intel/T2 Macs the Touch Bar backlight is an Apple HID device (05ac:8102,
//! usage page 0xff12). Feature report 1 carries a dimming step (1 = normal,
//! 2 = dimmed, 3+ = off) and the brightness factor. The system raises the step
//! after a period without input, so while the bar should stay awake we watch
//! the report and put the step back to 1 whenever it changes.
//!
//! On Apple Silicon models there is no HID backlight; the same role is served
//! by `DFRBrightnessClient` in `dfr.rs`. `Backlight::open` picks whichever
//! backend this Mac has.

use std::ffi::{c_char, c_int, c_long, c_void, CString};
use std::ptr;
use std::time::{Duration, Instant};

use super::dfr::DfrBrightness;

const VENDOR_ID: i32 = 0x05ac;
const PRODUCT_ID: i32 = 0x8102;
const USAGE_PAGE: i32 = 0xff12;
const USAGE: i32 = 1;

const REPORT_ID: c_long = 1;
const REPORT_TYPE_FEATURE: c_int = 2;
const REPORT_LEN: usize = 11;
const STEP_NORMAL: u8 = 1;
const CHECK_INTERVAL: Duration = Duration::from_millis(250);
const MAX_READ_FAILURES: u32 = 4;

const CF_NUMBER_SINT32: c_long = 3;
const CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_IO_RETURN_SUCCESS: i32 = 0;

type CFTypeRef = *mut c_void;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorDefault: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;

    fn CFStringCreateWithCString(
        allocator: *const c_void,
        text: *const c_char,
        encoding: u32,
    ) -> CFTypeRef;
    fn CFNumberCreate(allocator: *const c_void, kind: c_long, value: *const c_void) -> CFTypeRef;
    fn CFDictionaryCreateMutable(
        allocator: *const c_void,
        capacity: c_long,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFTypeRef;
    fn CFDictionarySetValue(dict: CFTypeRef, key: *const c_void, value: *const c_void);
    fn CFSetGetCount(set: CFTypeRef) -> c_long;
    fn CFSetGetValues(set: CFTypeRef, values: *mut *const c_void);
    fn CFRetain(value: *const c_void) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOHIDManagerCreate(allocator: *const c_void, options: u32) -> *mut c_void;
    fn IOHIDManagerSetDeviceMatching(manager: *mut c_void, matching: *const c_void);
    fn IOHIDManagerCopyDevices(manager: *mut c_void) -> *mut c_void;
    fn IOHIDDeviceOpen(device: *mut c_void, options: u32) -> i32;
    fn IOHIDDeviceClose(device: *mut c_void, options: u32) -> i32;
    fn IOHIDDeviceGetReport(
        device: *mut c_void,
        report_type: c_int,
        report_id: c_long,
        report: *mut u8,
        report_length: *mut c_long,
    ) -> i32;
    fn IOHIDDeviceSetReport(
        device: *mut c_void,
        report_type: c_int,
        report_id: c_long,
        report: *const u8,
        report_length: c_long,
    ) -> i32;
}

/// Whether this Mac has a Touch Bar display, without keeping the guard open.
pub(super) fn is_available() -> bool {
    Backlight::open().is_some()
}

/// An open backlight guard, whichever backend this Mac provides.
pub(super) enum Backlight {
    Dfr(DfrBrightness),
    Intel(IntelBacklight),
}

impl Backlight {
    /// Opens the Touch Bar backlight guard if this Mac has one.
    pub(super) fn open() -> Option<Self> {
        if let Some(dfr) = DfrBrightness::open() {
            return Some(Self::Dfr(dfr));
        }
        IntelBacklight::open().map(Self::Intel)
    }

    pub(super) fn keep_awake(&mut self, now: Instant) -> bool {
        match self {
            Self::Dfr(dfr) => dfr.keep_awake(now),
            Self::Intel(intel) => intel.keep_awake(now),
        }
    }
}

/// An open handle to the Intel/T2 Touch Bar backlight HID device.
pub(super) struct IntelBacklight {
    device: *mut c_void,
    last_factor: Option<u32>,
    last_check: Option<Instant>,
    failures: u32,
}

// The device handle is only used from the main thread while `AWAKE` is held.
unsafe impl Send for IntelBacklight {}

impl IntelBacklight {
    /// Opens the HID backlight device if this Mac has one (Intel/T2 models do;
    /// Apple Silicon models don't).
    fn open() -> Option<Self> {
        let device = unsafe { open_device() }?;
        Some(Self {
            device,
            last_factor: None,
            last_check: None,
            failures: 0,
        })
    }

    /// Checks the dimming step at most four times a second and resets it to
    /// normal when the system has dimmed or switched off the Touch Bar.
    /// Returns false once the device stops answering so the caller can close
    /// this handle and try to open the device again.
    fn keep_awake(&mut self, now: Instant) -> bool {
        if self
            .last_check
            .is_some_and(|at| now.saturating_duration_since(at) < CHECK_INTERVAL)
        {
            return true;
        }
        self.last_check = Some(now);
        let Some(mut report) = self.read_report() else {
            self.failures += 1;
            return self.failures < MAX_READ_FAILURES;
        };
        self.failures = 0;
        if !restore_normal_step(&mut report, &mut self.last_factor) {
            return true;
        }
        unsafe {
            IOHIDDeviceSetReport(
                self.device,
                REPORT_TYPE_FEATURE,
                REPORT_ID,
                report.as_ptr(),
                REPORT_LEN as c_long,
            );
        }
        true
    }

    fn read_report(&self) -> Option<[u8; REPORT_LEN]> {
        let mut report = [0u8; REPORT_LEN];
        report[0] = REPORT_ID as u8;
        let mut length = REPORT_LEN as c_long;
        let status = unsafe {
            IOHIDDeviceGetReport(
                self.device,
                REPORT_TYPE_FEATURE,
                REPORT_ID,
                report.as_mut_ptr(),
                &mut length,
            )
        };
        (status == K_IO_RETURN_SUCCESS && length as usize >= REPORT_LEN).then_some(report)
    }
}

impl Drop for IntelBacklight {
    fn drop(&mut self) {
        unsafe {
            IOHIDDeviceClose(self.device, 0);
            CFRelease(self.device);
        }
    }
}

/// Restores a dimmed or switched-off backlight report to the normal step,
/// keeping the last brightness factor seen in the normal state. Returns true
/// when the report needs to be written back to the device.
fn restore_normal_step(report: &mut [u8; REPORT_LEN], last_factor: &mut Option<u32>) -> bool {
    let factor = read_u32(&report[7..11]);
    if report[2] == STEP_NORMAL {
        if factor > 0 {
            *last_factor = Some(factor);
        }
        return false;
    }
    report[2] = STEP_NORMAL;
    if let Some(factor) = *last_factor {
        report[7..11].copy_from_slice(&factor.to_le_bytes());
    }
    true
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn set_number(dict: CFTypeRef, key: &str, value: i32) {
    let Ok(key) = CString::new(key) else {
        return;
    };
    unsafe {
        let cf_key =
            CFStringCreateWithCString(kCFAllocatorDefault, key.as_ptr(), CF_STRING_ENCODING_UTF8);
        let cf_value = CFNumberCreate(
            kCFAllocatorDefault,
            CF_NUMBER_SINT32,
            ptr::addr_of!(value).cast(),
        );
        if !cf_key.is_null() && !cf_value.is_null() {
            CFDictionarySetValue(dict, cf_key, cf_value);
        }
        if !cf_key.is_null() {
            CFRelease(cf_key);
        }
        if !cf_value.is_null() {
            CFRelease(cf_value);
        }
    }
}

unsafe fn open_device() -> Option<*mut c_void> {
    let manager = IOHIDManagerCreate(kCFAllocatorDefault, 0);
    if manager.is_null() {
        return None;
    }

    let key_callbacks = ptr::addr_of!(kCFTypeDictionaryKeyCallBacks).cast::<c_void>();
    let value_callbacks = ptr::addr_of!(kCFTypeDictionaryValueCallBacks).cast::<c_void>();
    let matching =
        CFDictionaryCreateMutable(kCFAllocatorDefault, 0, key_callbacks, value_callbacks);
    if matching.is_null() {
        CFRelease(manager);
        return None;
    }

    set_number(matching, "VendorID", VENDOR_ID);
    set_number(matching, "ProductID", PRODUCT_ID);
    set_number(matching, "PrimaryUsagePage", USAGE_PAGE);
    set_number(matching, "PrimaryUsage", USAGE);
    IOHIDManagerSetDeviceMatching(manager, matching);

    let devices = IOHIDManagerCopyDevices(manager);
    let mut opened = None;
    if !devices.is_null() {
        if CFSetGetCount(devices) > 0 {
            let mut values = [ptr::null::<c_void>(); 1];
            CFSetGetValues(devices, values.as_mut_ptr());
            let device = values[0] as *mut c_void;
            if !device.is_null() && IOHIDDeviceOpen(device, 0) == K_IO_RETURN_SUCCESS {
                CFRetain(device);
                opened = Some(device);
            }
        }
        CFRelease(devices);
    }
    CFRelease(matching);
    CFRelease(manager);
    opened
}

#[cfg(test)]
mod tests {
    use super::{restore_normal_step, REPORT_LEN, STEP_NORMAL};

    fn report(step: u8, factor: u32) -> [u8; REPORT_LEN] {
        let mut bytes = [0u8; REPORT_LEN];
        bytes[0] = 1;
        bytes[1] = 5;
        bytes[2] = step;
        bytes[7..11].copy_from_slice(&factor.to_le_bytes());
        bytes
    }

    #[test]
    fn normal_reports_are_left_alone_and_remember_the_factor() {
        let mut last_factor = None;
        let mut normal = report(STEP_NORMAL, 640);
        assert!(!restore_normal_step(&mut normal, &mut last_factor));
        assert_eq!(last_factor, Some(640));
        assert_eq!(normal[2], STEP_NORMAL);
    }

    #[test]
    fn dimmed_and_off_reports_are_restored_to_normal() {
        let mut last_factor = None;
        let mut normal = report(STEP_NORMAL, 1000);
        assert!(!restore_normal_step(&mut normal, &mut last_factor));

        for step in [2, 3, 4] {
            let mut dimmed = report(step, 250);
            assert!(restore_normal_step(&mut dimmed, &mut last_factor));
            assert_eq!(dimmed[2], STEP_NORMAL);
            assert_eq!(u32::from_le_bytes(dimmed[7..11].try_into().unwrap()), 1000);
        }
    }

    #[test]
    fn first_detected_dim_keeps_the_reported_factor_without_history() {
        let mut last_factor = None;
        let mut dimmed = report(2, 300);
        assert!(restore_normal_step(&mut dimmed, &mut last_factor));
        assert_eq!(dimmed[2], STEP_NORMAL);
        assert_eq!(u32::from_le_bytes(dimmed[7..11].try_into().unwrap()), 300);
        assert_eq!(last_factor, None);
    }
}

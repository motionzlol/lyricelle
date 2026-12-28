//! Minimal Objective-C, libc, libdispatch, and Foundation bindings.

use std::ffi::{c_char, c_int, c_void, CStr};

pub(super) const RTLD_NOW: c_int = 2;

#[repr(C)]
pub(super) struct ObjcObject {
    _private: [u8; 0],
}

pub(super) type Id = *mut ObjcObject;
pub(super) type Sel = *const c_void;

#[cfg(target_arch = "aarch64")]
pub(super) type Bool = bool;
#[cfg(not(target_arch = "aarch64"))]
pub(super) type Bool = i8;

pub(super) fn c_bool(value: bool) -> Bool {
    #[cfg(target_arch = "aarch64")]
    {
        value
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        i8::from(value)
    }
}

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[link(name = "objc")]
extern "C" {
    pub(super) fn objc_getClass(name: *const c_char) -> Id;
    pub(super) fn sel_registerName(name: *const c_char) -> Sel;
    pub(super) fn objc_msgSend();
}

extern "C" {
    pub(super) static _NSConcreteGlobalBlock: c_void;
    pub(super) fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    pub(super) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;

    pub(super) fn dispatch_get_global_queue(identifier: i64, flags: u64) -> *mut c_void;
    pub(super) fn dispatch_semaphore_create(value: isize) -> *mut c_void;
    pub(super) fn dispatch_semaphore_wait(semaphore: *mut c_void, timeout: u64) -> isize;
    pub(super) fn dispatch_semaphore_signal(semaphore: *mut c_void) -> isize;
    pub(super) fn dispatch_time(when: u64, delta: i64) -> u64;
}

macro_rules! msg {
    ($ret:ty, ($($arg_ty:ty),*), $receiver:expr, $name:expr $(, $arg:expr)*) => {{
        #[allow(unused_unsafe)]
        let send: unsafe extern "C" fn(
            $crate::ffi::Id,
            $crate::ffi::Sel $(, $arg_ty)*
        ) -> $ret = unsafe {
            std::mem::transmute($crate::ffi::objc_msgSend as unsafe extern "C" fn())
        };
        #[allow(unused_unsafe)]
        let result = unsafe {
            send(
                $receiver,
                $crate::ffi::sel_registerName($name.as_ptr()) $(, $arg)*,
            )
        };
        result
    }};
}

pub(crate) use msg;

pub(super) unsafe fn class(name: &CStr) -> Id {
    objc_getClass(name.as_ptr())
}

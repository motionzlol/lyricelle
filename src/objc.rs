//! Low-level Objective-C runtime, AppKit/Foundation, geometry, and libc glue.
//!
//! Callers send messages with [`msg!`], which casts `objc_msgSend` to the C
//! signature of each method.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

/// An opaque Objective-C object (or class) pointer.
#[repr(C)]
pub(crate) struct ObjcObject {
    _private: [u8; 0],
}

pub(crate) type Id = *mut ObjcObject;
pub(crate) type Sel = *const c_void;
pub(crate) type Imp = *const c_void;
pub(crate) type Method = *const c_void;

/// Objective-C's `BOOL`: `signed char` on Intel, `bool` on Apple silicon.
#[cfg(target_arch = "aarch64")]
pub(crate) type Bool = bool;
#[cfg(not(target_arch = "aarch64"))]
pub(crate) type Bool = i8;

pub(crate) fn c_bool(value: bool) -> Bool {
    #[cfg(target_arch = "aarch64")]
    {
        value
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        i8::from(value)
    }
}

pub(crate) fn bool_from_c(value: Bool) -> bool {
    value != c_bool(false)
}

/// Geometry structs used by `-[NSView setFrame:]`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CGPoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CGSize {
    pub(crate) width: f64,
    pub(crate) height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CGRect {
    pub(crate) origin: CGPoint,
    pub(crate) size: CGSize,
}

pub(crate) const fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect {
        origin: CGPoint { x, y },
        size: CGSize { width, height },
    }
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[link(name = "QuartzCore", kind = "framework")]
extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    /// Creates a +1 grayscale CGColor; release with `CGColorRelease`.
    pub(crate) fn CGColorCreateGenericGray(gray: f64, alpha: f64) -> Id;
    pub(crate) fn CGColorRelease(color: Id);
}

#[link(name = "objc")]
extern "C" {
    pub(crate) fn objc_getClass(name: *const c_char) -> Id;
    pub(crate) fn sel_registerName(name: *const c_char) -> Sel;
    pub(crate) fn objc_allocateClassPair(
        superclass: Id,
        name: *const c_char,
        extra_bytes: usize,
    ) -> Id;
    pub(crate) fn objc_registerClassPair(cls: Id);
    pub(crate) fn class_addMethod(cls: Id, name: Sel, imp: Imp, types: *const c_char) -> Bool;
    pub(crate) fn class_getClassMethod(cls: Id, name: Sel) -> Method;
    pub(crate) fn class_getInstanceMethod(cls: Id, name: Sel) -> Method;
    pub(crate) fn method_getImplementation(method: Method) -> Imp;
    pub(crate) fn objc_msgSend();
}

extern "C" {
    pub(crate) fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
    pub(crate) fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    pub(crate) fn dlerror() -> *const c_char;
}

extern "C" {
    pub(crate) static NSTouchBarItemIdentifierFixedSpaceSmall: Id;
}

extern "C" {
    pub(crate) static NSFontAttributeName: Id;
    pub(crate) static NSForegroundColorAttributeName: Id;
}

extern "C" {
    pub(crate) static NSRunLoopCommonModes: Id;
}

/// Sends `receiver name:args...` with an explicit return type and argument types.
macro_rules! msg {
    ($ret:ty, ($($arg_ty:ty),*), $receiver:expr, $name:expr $(, $arg:expr)*) => {{
        #[allow(unused_unsafe)]
        let send: unsafe extern "C" fn(
            $crate::objc::Id,
            $crate::objc::Sel $(, $arg_ty)*
        ) -> $ret = unsafe {
            std::mem::transmute($crate::objc::objc_msgSend as unsafe extern "C" fn())
        };
        #[allow(unused_unsafe)]
        let result = unsafe { send($receiver, $crate::objc::sel($name) $(, $arg)*) };
        result
    }};
}

pub(crate) use msg;

#[inline]
pub(crate) unsafe fn class(name: &CStr) -> Id {
    objc_getClass(name.as_ptr())
}

#[inline]
pub(crate) unsafe fn sel(name: &CStr) -> Sel {
    sel_registerName(name.as_ptr())
}

/// Returns the class-method IMP for `name`, or `None` if unavailable.
pub(crate) unsafe fn class_method_imp(cls: Id, name: &CStr) -> Option<Imp> {
    let method = class_getClassMethod(cls, sel(name));
    if method.is_null() {
        return None;
    }
    let implementation = method_getImplementation(method);
    (!implementation.is_null()).then_some(implementation)
}

/// Returns the instance-method IMP for `name`, or `None` if unavailable.
pub(crate) unsafe fn instance_method_imp(cls: Id, name: &CStr) -> Option<Imp> {
    let method = class_getInstanceMethod(cls, sel(name));
    if method.is_null() {
        return None;
    }
    let implementation = method_getImplementation(method);
    (!implementation.is_null()).then_some(implementation)
}

/// Creates a +1 retained `NSString` from UTF-8 text; the caller must `release` it.
///
/// # Panics
/// Panics if `text` contains an interior NUL byte.
pub(crate) unsafe fn nsstring(text: &str) -> Id {
    let utf8 = CString::new(text).expect("text passed to AppKit must not contain NUL bytes");
    let allocated = msg!(Id, (), class(c"NSString"), c"alloc");
    msg!(
        Id,
        (*const c_char),
        allocated,
        c"initWithUTF8String:",
        utf8.as_ptr()
    )
}

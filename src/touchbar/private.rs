//! Guarded lookups for the private Touch Bar APIs used to show a persistent
//! system-modal bar from a background app. A missing symbol fails at load time
//! with a readable error instead of crashing.

use std::ffi::{c_int, c_void, CStr};

use crate::objc::{self, c_bool, class, class_method_imp, sel, Bool, Id, Imp, Sel};

const RTLD_NOW: c_int = 2;
const EXPANDED_BAR_PLACEMENT: i64 = 1;
const DFR_FRAMEWORK_PATH: &CStr =
    c"/System/Library/PrivateFrameworks/DFRFoundation.framework/DFRFoundation";

type PresentModalFn = unsafe extern "C" fn(Id, Sel, Id, i64, Id);
type ModalBarFn = unsafe extern "C" fn(Id, Sel, Id);
type TrayItemFn = unsafe extern "C" fn(Id, Sel, Id);
type SetPresenceFn = unsafe extern "C" fn(Id, Bool);
type CloseBoxFn = unsafe extern "C" fn(Bool);

/// Resolved private functions; the framework handle stays open for the process.
#[derive(Clone, Copy)]
pub(super) struct PrivateApi {
    touch_bar: Id,
    touch_bar_item: Id,
    present_modal: PresentModalFn,
    minimize_modal: ModalBarFn,
    dismiss_modal: ModalBarFn,
    add_tray_item: TrayItemFn,
    remove_tray_item: Option<TrayItemFn>,
    set_strip_presence: SetPresenceFn,
    set_close_box_visible: CloseBoxFn,
}

impl PrivateApi {
    /// Resolves all required symbols and methods, or reports what is missing.
    pub(super) fn load() -> Result<Self, String> {
        unsafe {
            let dfr = objc::dlopen(DFR_FRAMEWORK_PATH.as_ptr(), RTLD_NOW);
            if dfr.is_null() {
                return Err(format!(
                    "could not load DFRFoundation.framework: {}",
                    dl_error()
                ));
            }

            let set_strip_presence_ptr =
                dfr_symbol(dfr, c"DFRElementSetControlStripPresenceForIdentifier")?;
            let close_box_ptr = dfr_symbol(dfr, c"DFRSystemModalShowsCloseBoxWhenFrontMost")?;

            let touch_bar = class(c"NSTouchBar");
            let touch_bar_item = class(c"NSTouchBarItem");

            let present_imp = method_imp(
                touch_bar,
                c"presentSystemModalTouchBar:placement:systemTrayItemIdentifier:",
                "presentSystemModalTouchBar:placement:systemTrayItemIdentifier:",
            )?;
            let minimize_imp = method_imp(
                touch_bar,
                c"minimizeSystemModalTouchBar:",
                "minimizeSystemModalTouchBar:",
            )?;
            let dismiss_imp = method_imp(
                touch_bar,
                c"dismissSystemModalTouchBar:",
                "dismissSystemModalTouchBar:",
            )?;
            let add_tray_imp =
                method_imp(touch_bar_item, c"addSystemTrayItem:", "addSystemTrayItem:")?;
            let remove_tray_imp = class_method_imp(touch_bar_item, c"removeSystemTrayItem:");

            Ok(Self {
                touch_bar,
                touch_bar_item,
                present_modal: std::mem::transmute::<Imp, PresentModalFn>(present_imp),
                minimize_modal: std::mem::transmute::<Imp, ModalBarFn>(minimize_imp),
                dismiss_modal: std::mem::transmute::<Imp, ModalBarFn>(dismiss_imp),
                add_tray_item: std::mem::transmute::<Imp, TrayItemFn>(add_tray_imp),
                remove_tray_item: remove_tray_imp
                    .map(|imp| std::mem::transmute::<Imp, TrayItemFn>(imp)),
                set_strip_presence: std::mem::transmute::<*mut c_void, SetPresenceFn>(
                    set_strip_presence_ptr,
                ),
                set_close_box_visible: std::mem::transmute::<*mut c_void, CloseBoxFn>(
                    close_box_ptr,
                ),
            })
        }
    }

    pub(super) fn present(&self, bar: Id, strip_identifier: Id) {
        unsafe {
            let selector = sel(c"presentSystemModalTouchBar:placement:systemTrayItemIdentifier:");
            (self.present_modal)(
                self.touch_bar,
                selector,
                bar,
                EXPANDED_BAR_PLACEMENT,
                strip_identifier,
            );
        }
    }

    pub(super) fn minimize(&self, bar: Id) {
        unsafe {
            (self.minimize_modal)(self.touch_bar, sel(c"minimizeSystemModalTouchBar:"), bar);
        }
    }

    pub(super) fn dismiss(&self, bar: Id) {
        unsafe {
            (self.dismiss_modal)(self.touch_bar, sel(c"dismissSystemModalTouchBar:"), bar);
        }
    }

    pub(super) fn add_tray_item(&self, item: Id) {
        unsafe {
            (self.add_tray_item)(self.touch_bar_item, sel(c"addSystemTrayItem:"), item);
        }
    }

    pub(super) fn remove_tray_item(&self, item: Id) {
        if let Some(remove) = self.remove_tray_item {
            unsafe {
                remove(self.touch_bar_item, sel(c"removeSystemTrayItem:"), item);
            }
        }
    }

    /// Re-registers the Control Strip item so it recovers after a Touch Bar
    /// service restart, removing the previous registration first when the
    /// private remove method is available so repeated presents cannot
    /// duplicate it. Returns `false` when the remove method is unavailable.
    pub(super) fn reregister_tray_item(&self, item: Id) -> bool {
        let Some(remove) = self.remove_tray_item else {
            return false;
        };
        unsafe {
            remove(self.touch_bar_item, sel(c"removeSystemTrayItem:"), item);
        }
        self.add_tray_item(item);
        true
    }

    pub(super) fn set_strip_presence(&self, identifier: Id, present: bool) {
        unsafe {
            (self.set_strip_presence)(identifier, c_bool(present));
        }
    }

    pub(super) fn set_close_box_visible(&self, visible: bool) {
        unsafe {
            (self.set_close_box_visible)(c_bool(visible));
        }
    }
}

unsafe fn dfr_symbol(handle: *mut c_void, name: &CStr) -> Result<*mut c_void, String> {
    let symbol = objc::dlsym(handle, name.as_ptr());
    if symbol.is_null() {
        Err(format!(
            "{} is unavailable: {}",
            name.to_string_lossy(),
            dl_error()
        ))
    } else {
        Ok(symbol)
    }
}

unsafe fn dl_error() -> String {
    let message = objc::dlerror();
    if message.is_null() {
        "unknown dynamic loader error".to_owned()
    } else {
        CStr::from_ptr(message).to_string_lossy().into_owned()
    }
}

unsafe fn method_imp(cls: Id, selector: &CStr, description: &str) -> Result<Imp, String> {
    class_method_imp(cls, selector)
        .ok_or_else(|| format!("{description} is unavailable on this macOS version"))
}

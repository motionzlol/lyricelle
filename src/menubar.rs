//! Menu bar status item and update alert UI.
//!
//! App-level AppKit chrome outside the Touch Bar itself: the `♪` status item
//! (Show, Check for Updates…, Quit) and the alert used to surface update-check
//! results. `app.rs` keeps the delegate actions and lifecycle glue.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::objc::{self, c_bool, class, msg, sel, Id};
use crate::update::Notice;

/// NSVariableStatusItemLength.
const STATUS_ITEM_LENGTH: f64 = -1.0;
/// NSAlertFirstButtonReturn.
const ALERT_FIRST_BUTTON: i64 = 1000;
const STATUS_BUTTON_TITLE: &str = "♪";
const STATUS_BUTTON_TOOLTIP: &str = "Lyricelle";
const MENU_SHOW: &str = "Show Lyricelle";
const MENU_CHECK_UPDATES: &str = "Check for Updates…";
const MENU_QUIT: &str = "Quit Lyricelle";

/// True while an update alert's modal loop is running, so nested main-loop
/// ticks defer queued notices instead of stacking another `runModal`.
static ALERT_OPEN: AtomicBool = AtomicBool::new(false);

/// Adds a menu bar status item whose menu actions target `target` (the app
/// delegate, which implements `showBar:`, `checkForUpdates:`, and `quitApp:`).
pub(crate) unsafe fn install_status_item(target: Id) {
    let bar = msg!(Id, (), class(c"NSStatusBar"), c"systemStatusBar");
    if bar.is_null() {
        return;
    }
    let item = msg!(Id, (f64), bar, c"statusItemWithLength:", STATUS_ITEM_LENGTH);
    if item.is_null() {
        return;
    }
    // `statusItemWithLength:` returns an autoreleased object. Keep it alive for
    // the life of the process; the system removes it when the app exits.
    let _retained: Id = msg!(Id, (), item, c"retain");

    let button: Id = msg!(Id, (), item, c"button");
    if !button.is_null() {
        let title = objc::nsstring(STATUS_BUTTON_TITLE);
        msg!((), (Id), button, c"setTitle:", title);
        msg!((), (), title, c"release");
        let tooltip = objc::nsstring(STATUS_BUTTON_TOOLTIP);
        msg!((), (Id), button, c"setToolTip:", tooltip);
        msg!((), (), tooltip, c"release");
    }

    let menu = msg!(Id, (), msg!(Id, (), class(c"NSMenu"), c"alloc"), c"init");
    if menu.is_null() {
        return;
    }
    add_menu_item(menu, MENU_SHOW, sel(c"showBar:"), target);
    add_menu_item(menu, MENU_CHECK_UPDATES, sel(c"checkForUpdates:"), target);
    let separator = msg!(Id, (), class(c"NSMenuItem"), c"separatorItem");
    msg!((), (Id), menu, c"addItem:", separator);
    add_menu_item(menu, MENU_QUIT, sel(c"quitApp:"), target);
    msg!((), (Id), item, c"setMenu:", menu);
    msg!((), (), menu, c"release");
}

unsafe fn add_menu_item(menu: Id, title: &str, action: objc::Sel, target: Id) {
    let title_string = objc::nsstring(title);
    let empty = objc::nsstring("");
    let item = msg!(
        Id,
        (Id, objc::Sel, Id),
        msg!(Id, (), class(c"NSMenuItem"), c"alloc"),
        c"initWithTitle:action:keyEquivalent:",
        title_string,
        action,
        empty
    );
    msg!((), (), title_string, c"release");
    msg!((), (), empty, c"release");
    if item.is_null() {
        return;
    }
    msg!((), (Id), item, c"setTarget:", target);
    msg!((), (Id), menu, c"addItem:", item);
    msg!((), (), item, c"release");
}

/// Shows the next queued update-check notice, unless an alert is already open.
/// Notices that arrive while a modal alert is up stay queued for a later tick.
pub(crate) unsafe fn show_pending_notice() {
    if ALERT_OPEN.load(Ordering::Relaxed) {
        return;
    }
    let Some(notice) = crate::update::take_notice() else {
        return;
    };
    show_update_notice(notice);
}

/// Presents an update-check outcome. Update-available notices offer an Open
/// Release Page button; other outcomes just have OK.
unsafe fn show_update_notice(notice: Notice) {
    let current = crate::update::current_version();
    let (title, body, url) = match notice {
        Notice::UpdateAvailable(info) => (
            format!("Lyricelle {} is available", info.version),
            format!(
                "You have Lyricelle {current}. Open the release page, download the build for your Mac, then quit and replace the app in Applications."
            ),
            Some(info.url),
        ),
        Notice::UpToDate => (
            "Lyricelle is up to date".to_owned(),
            format!("You have the latest version ({current})."),
            None,
        ),
        Notice::Failed(error) => (
            "Update check failed".to_owned(),
            format!("Could not check for updates: {error}"),
            None,
        ),
    };

    let alert = msg!(Id, (), msg!(Id, (), class(c"NSAlert"), c"alloc"), c"init");
    if alert.is_null() {
        return;
    }
    set_alert_text(alert, c"setMessageText:", &title);
    set_alert_text(alert, c"setInformativeText:", &body);
    let has_url = url.is_some();
    add_alert_button(alert, if has_url { "Open Release Page" } else { "OK" });
    if has_url {
        add_alert_button(alert, "Later");
    }

    let app = msg!(Id, (), class(c"NSApplication"), c"sharedApplication");
    if !app.is_null() {
        msg!(
            (),
            (objc::Bool),
            app,
            c"activateIgnoringOtherApps:",
            c_bool(true)
        );
    }
    ALERT_OPEN.store(true, Ordering::Release);
    let response: i64 = msg!(i64, (), alert, c"runModal");
    ALERT_OPEN.store(false, Ordering::Release);
    msg!((), (), alert, c"release");
    if let Some(url) = url {
        if response == ALERT_FIRST_BUTTON {
            open_url(&url);
        }
    }
}

unsafe fn set_alert_text(alert: Id, selector: &CStr, text: &str) {
    let string = objc::nsstring(text);
    msg!((), (Id), alert, selector, string);
    msg!((), (), string, c"release");
}

unsafe fn add_alert_button(alert: Id, title: &str) {
    let string = objc::nsstring(title);
    let _button: Id = msg!(Id, (Id), alert, c"addButtonWithTitle:", string);
    msg!((), (), string, c"release");
}

unsafe fn open_url(url: &str) {
    let text = objc::nsstring(url);
    let ns_url = msg!(Id, (Id), class(c"NSURL"), c"URLWithString:", text);
    msg!((), (), text, c"release");
    if ns_url.is_null() {
        return;
    }
    let workspace = msg!(Id, (), class(c"NSWorkspace"), c"sharedWorkspace");
    if !workspace.is_null() {
        msg!(objc::Bool, (Id), workspace, c"openURL:", ns_url);
    }
}

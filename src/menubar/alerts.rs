//! Update-check alerts shown from the menu bar item.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::objc::{self, class, msg, Id};
use crate::update::Notice;

/// NSAlertFirstButtonReturn.
const ALERT_FIRST_BUTTON: i64 = 1000;

/// True while an update alert's modal loop is running, so nested main-loop
/// ticks defer queued notices instead of stacking another `runModal`.
static ALERT_OPEN: AtomicBool = AtomicBool::new(false);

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
            objc::c_bool(true)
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

unsafe fn set_alert_text(alert: Id, selector: &std::ffi::CStr, text: &str) {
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

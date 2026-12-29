//! Menu bar status item, lyrics renderer, and update alert UI.
//!
//! App-level AppKit chrome outside the Touch Bar: the `♪` status item (Show,
//! Check for Updates…, Quit) whose button doubles as the lyric display on Macs
//! without a Touch Bar, and the alert used to surface update-check results.

mod alerts;
pub(crate) mod lyrics;

use crate::objc::{self, class, msg, sel, Id};

pub(crate) use alerts::show_pending_notice;

/// NSVariableStatusItemLength.
const STATUS_ITEM_LENGTH: f64 = -1.0;
const STATUS_BUTTON_TITLE: &str = "♪";
const STATUS_BUTTON_TOOLTIP: &str = "Lyricelle";
const MENU_SHOW: &str = "Show Lyricelle";
const MENU_CHECK_UPDATES: &str = "Check for Updates…";
const MENU_QUIT: &str = "Quit Lyricelle";

/// Adds a menu bar status item whose menu actions target `target` (the app
/// delegate, which implements `showBar:`, `checkForUpdates:`, and `quitApp:`).
/// Returns the status button, or null if the item could not be created.
pub(crate) unsafe fn install_status_item(target: Id) -> Id {
    let bar = msg!(Id, (), class(c"NSStatusBar"), c"systemStatusBar");
    if bar.is_null() {
        return std::ptr::null_mut();
    }
    let item = msg!(Id, (f64), bar, c"statusItemWithLength:", STATUS_ITEM_LENGTH);
    if item.is_null() {
        return std::ptr::null_mut();
    }
    // `statusItemWithLength:` returns an autoreleased object. Keep it alive for
    // the life of the process; the system removes it when the app exits.
    let _retained: Id = msg!(Id, (), item, c"retain");

    let button: Id = msg!(Id, (), item, c"button");
    if button.is_null() {
        return std::ptr::null_mut();
    }
    let title = objc::nsstring(STATUS_BUTTON_TITLE);
    msg!((), (Id), button, c"setTitle:", title);
    msg!((), (), title, c"release");
    let tooltip = objc::nsstring(STATUS_BUTTON_TOOLTIP);
    msg!((), (Id), button, c"setToolTip:", tooltip);
    msg!((), (), tooltip, c"release");

    let menu = msg!(Id, (), msg!(Id, (), class(c"NSMenu"), c"alloc"), c"init");
    if menu.is_null() {
        return button;
    }
    add_menu_item(menu, MENU_SHOW, sel(c"showBar:"), target);
    add_menu_item(menu, MENU_CHECK_UPDATES, sel(c"checkForUpdates:"), target);
    let separator = msg!(Id, (), class(c"NSMenuItem"), c"separatorItem");
    msg!((), (Id), menu, c"addItem:", separator);
    add_menu_item(menu, MENU_QUIT, sel(c"quitApp:"), target);
    msg!((), (Id), item, c"setMenu:", menu);
    msg!((), (), menu, c"release");
    button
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

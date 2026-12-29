//! Menu bar status item, lyrics renderer, and update alert UI.
//!
//! App-level AppKit chrome outside the Touch Bar: the `♪` status item (Show,
//! Check for Updates…, Quit) whose button doubles as the lyric display on Macs
//! without a Touch Bar, and the alert used to surface update-check results.

mod alerts;
pub(crate) mod lyrics;

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::config::DisplayChoice;
use crate::objc::{self, c_bool, class, msg, sel, Id};

pub(crate) use alerts::show_pending_notice;

/// NSVariableStatusItemLength.
const STATUS_ITEM_LENGTH: f64 = -1.0;
const STATUS_BUTTON_TITLE: &str = "♪";
const STATUS_BUTTON_TOOLTIP: &str = "Lyricelle";
const MENU_SHOW: &str = "Show Lyricelle";
const MENU_CHECK_UPDATES: &str = "Check for Updates…";
const MENU_DISPLAY: &str = "Display";
const MENU_MENUBAR: &str = "Menu Bar";
const MENU_TOUCHBAR: &str = "Touch Bar";
const MENU_BOTH: &str = "Both";
const MENU_QUIT: &str = "Quit Lyricelle";

/// Menu item tags for the Display submenu; the index is the tag.
const TAG_MENUBAR: i64 = 0;
const TAG_TOUCHBAR: i64 = 1;
const TAG_BOTH: i64 = 2;

static DISPLAY_ITEMS: [AtomicPtr<objc::ObjcObject>; 3] = [
    AtomicPtr::new(ptr::null_mut()),
    AtomicPtr::new(ptr::null_mut()),
    AtomicPtr::new(ptr::null_mut()),
];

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
    add_display_submenu(menu, target);
    let second_separator = msg!(Id, (), class(c"NSMenuItem"), c"separatorItem");
    msg!((), (Id), menu, c"addItem:", second_separator);
    add_menu_item(menu, MENU_QUIT, sel(c"quitApp:"), target);
    msg!((), (Id), item, c"setMenu:", menu);
    msg!((), (), menu, c"release");
    button
}

/// Adds the Display submenu with the three mode items; the delegate's
/// `selectDisplay:` action reads the item tag to pick one.
unsafe fn add_display_submenu(menu: Id, target: Id) {
    let submenu = msg!(Id, (), msg!(Id, (), class(c"NSMenu"), c"alloc"), c"init");
    if submenu.is_null() {
        return;
    }
    // Auto-enabling overrides setEnabled: on the display items.
    msg!(
        (),
        (objc::Bool),
        submenu,
        c"setAutoenablesItems:",
        c_bool(false)
    );
    let choices = [
        (TAG_MENUBAR, MENU_MENUBAR),
        (TAG_TOUCHBAR, MENU_TOUCHBAR),
        (TAG_BOTH, MENU_BOTH),
    ];
    for (tag, title) in choices {
        let item = add_menu_item(submenu, title, sel(c"selectDisplay:"), target);
        if item.is_null() {
            continue;
        }
        msg!((), (i64), item, c"setTag:", tag);
        DISPLAY_ITEMS[tag as usize].store(item, Ordering::Release);
    }

    let title = objc::nsstring(MENU_DISPLAY);
    let empty = objc::nsstring("");
    let display_item = msg!(
        Id,
        (Id, objc::Sel, Id),
        msg!(Id, (), class(c"NSMenuItem"), c"alloc"),
        c"initWithTitle:action:keyEquivalent:",
        title,
        ptr::null(),
        empty
    );
    msg!((), (), title, c"release");
    msg!((), (), empty, c"release");
    if !display_item.is_null() {
        msg!((), (Id), display_item, c"setSubmenu:", submenu);
        msg!((), (Id), menu, c"addItem:", display_item);
        msg!((), (), display_item, c"release");
    }
    msg!((), (), submenu, c"release");
}

/// Updates the Display submenu checkmarks and disables the Touch Bar choices
/// when this Mac has no usable Touch Bar.
pub(crate) fn set_display_menu_state(choice: DisplayChoice, has_touchbar: bool) {
    let selected = match choice {
        DisplayChoice::Auto => {
            if has_touchbar {
                TAG_TOUCHBAR
            } else {
                TAG_MENUBAR
            }
        }
        DisplayChoice::MenuBar => TAG_MENUBAR,
        DisplayChoice::TouchBar => TAG_TOUCHBAR,
        DisplayChoice::Both => TAG_BOTH,
    };
    for (index, slot) in DISPLAY_ITEMS.iter().enumerate() {
        let tag = index as i64;
        let item = slot.load(Ordering::Acquire);
        if item.is_null() {
            continue;
        }
        let state: i64 = i64::from(tag == selected);
        msg!((), (i64), item, c"setState:", state);
        let enabled = tag == TAG_MENUBAR || has_touchbar;
        msg!((), (objc::Bool), item, c"setEnabled:", c_bool(enabled));
    }
}

unsafe fn add_menu_item(menu: Id, title: &str, action: objc::Sel, target: Id) -> Id {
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
        return item;
    }
    msg!((), (Id), item, c"setTarget:", target);
    msg!((), (Id), menu, c"addItem:", item);
    msg!((), (), item, c"release");
    item
}

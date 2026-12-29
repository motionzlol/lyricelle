//! sends playback + lyric state to the displays that are on.
//!
//! touch bar and menu bar are both optional. --display or the Display submenu
//! picks them; no touch bar (or a broken private api) falls back to the menu
//! bar. both stay wired to state, switching just shows/suspends them so
//! nothing needs replaying.

use std::sync::Mutex;

use crate::config::{DisplayChoice, APP_NAME};
use crate::lyrics::{self, Lookup, LyricsStatus};
use crate::menubar;
use crate::now_playing;
use crate::objc::Id;
use crate::settings;
use crate::sync::lock_or_recover;
use crate::touchbar;

struct Display {
    // touch bar views exist, state keeps flowing while hidden
    touchbar: bool,
    touchbar_shown: bool,
    menubar: bool,
    presented: bool,
    duration: f64,
}

static DISPLAY: Mutex<Option<Display>> = Mutex::new(None);

// which outputs a choice maps to given touch bar support. no touch bar means menu bar.
fn resolve(choice: DisplayChoice, has_touchbar: bool) -> (bool, bool) {
    let (touchbar, menubar) = match choice {
        DisplayChoice::Auto => (has_touchbar, !has_touchbar),
        DisplayChoice::MenuBar => (false, true),
        DisplayChoice::TouchBar => (true, false),
        DisplayChoice::Both => (true, true),
    };
    if touchbar && !has_touchbar {
        (false, true)
    } else {
        (touchbar, menubar)
    }
}

fn effective_choice(touchbar_shown: bool, menubar: bool) -> DisplayChoice {
    match (touchbar_shown, menubar) {
        (true, true) => DisplayChoice::Both,
        (true, false) => DisplayChoice::TouchBar,
        _ => DisplayChoice::MenuBar,
    }
}

// (touchbar installed, touchbar shown, menubar active)
fn flags() -> (bool, bool, bool) {
    lock_or_recover(&DISPLAY)
        .as_ref()
        .map(|display| (display.touchbar, display.touchbar_shown, display.menubar))
        .unwrap_or((false, false, false))
}

// set up displays at launch
pub(crate) fn start(choice: DisplayChoice, delegate: Id, idle_text: &str, status_button: Id) {
    let has_touchbar = touchbar::available();
    let (want_touchbar, mut want_menubar) = resolve(choice, has_touchbar);
    if matches!(choice, DisplayChoice::TouchBar | DisplayChoice::Both) && !has_touchbar {
        eprintln!("{APP_NAME}: no Touch Bar found; showing lyrics in the menu bar");
    }

    // install the touch bar whenever there is one so the menu can switch to
    // it instantly; suspend it while menu bar mode is on
    let mut installed = false;
    if has_touchbar {
        match touchbar::install(delegate, idle_text) {
            Ok(()) => installed = true,
            Err(message) => eprintln!("{APP_NAME}: {message}; showing lyrics in the menu bar"),
        }
    }
    let touchbar_shown = want_touchbar && installed;
    if want_touchbar && !installed {
        want_menubar = true;
    }
    let menubar_active = want_menubar || (want_touchbar && !installed);
    let effective = effective_choice(touchbar_shown, menubar_active);

    menubar::lyrics::install(status_button);
    menubar::lyrics::set_enabled(menubar_active);
    menubar::lyrics::set_presented(true);

    *lock_or_recover(&DISPLAY) = Some(Display {
        touchbar: installed,
        touchbar_shown,
        menubar: menubar_active,
        presented: true,
        duration: 0.0,
    });

    if touchbar_shown {
        touchbar::present();
    } else if installed {
        touchbar::suspend();
    }
    menubar::set_display_menu_state(effective, installed);

    match (touchbar_shown, menubar_active) {
        (true, true) => eprintln!(
            "{APP_NAME}: showing now playing + lyrics on the Touch Bar and the menu bar"
        ),
        (true, false) => eprintln!(
            "{APP_NAME}: showing now playing + lyrics on the Touch Bar (tap: play/pause, swipe: previous/next, ✕ closes; ♪ in the menu bar to quit)"
        ),
        _ => eprintln!("{APP_NAME}: showing now playing + lyrics in the menu bar"),
    }
}

// menu bar Display submenu action: flip outputs live + save the choice
pub(crate) fn select(choice: DisplayChoice) {
    let (installed, presented) = {
        let guard = lock_or_recover(&DISPLAY);
        let Some(display) = guard.as_ref() else {
            return;
        };
        (display.touchbar, display.presented)
    };
    let (want_touchbar, want_menubar) = resolve(choice, installed);
    let touchbar_shown = want_touchbar && installed;
    let menubar_active = want_menubar || (want_touchbar && !installed);

    if touchbar_shown {
        touchbar::present();
        if !presented {
            touchbar::minimize();
        }
    } else if installed {
        touchbar::suspend();
    }

    menubar::lyrics::set_enabled(menubar_active);
    if menubar_active {
        menubar::lyrics::set_presented(presented);
    }

    let effective = effective_choice(touchbar_shown, menubar_active);
    if let Some(display) = lock_or_recover(&DISPLAY).as_mut() {
        display.touchbar_shown = touchbar_shown;
        display.menubar = menubar_active;
    }
    menubar::set_display_menu_state(effective, installed);
    settings::save_display(effective);
}

// pump now-playing frames + lyric results on the main loop tick
pub(crate) fn tick() {
    let update = now_playing::take_update();
    if let Some(sample) = update.timing {
        let installed = {
            let mut guard = lock_or_recover(&DISPLAY);
            match guard.as_mut() {
                Some(display) => {
                    display.duration = sample.timing.duration;
                    display.touchbar
                }
                None => false,
            }
        };
        if installed {
            touchbar::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
        }
        menubar::lyrics::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
    }
    if let Some(track) = update.track {
        let (installed, duration) = {
            let guard = lock_or_recover(&DISPLAY);
            match guard.as_ref() {
                Some(display) => (display.touchbar, display.duration),
                None => (false, 0.0),
            }
        };
        if installed {
            touchbar::set_now_playing(&track);
        }
        menubar::lyrics::set_now_playing(&track);
        match lyrics::request(&track, duration) {
            Lookup::Started => set_lyrics_status(LyricsStatus::Loading),
            Lookup::Ready(status) => set_lyrics_status(status),
            Lookup::Unchanged => {}
        }
    }
    if let Some(status) = lyrics::take_update() {
        set_lyrics_status(status);
    }
    lyrics::maybe_retry();
    if flags().1 {
        touchbar::refresh_playback_time();
    }
}

fn set_lyrics_status(status: LyricsStatus) {
    if touchbar_installed() {
        touchbar::set_lyrics_status(status.clone());
    }
    menubar::lyrics::set_lyrics_status(status);
}

fn touchbar_installed() -> bool {
    flags().0
}

// show the bar (launch, strip button, reopen, SIGUSR1)
pub(crate) fn present() {
    let (touchbar_on, menubar_on) = set_presented(true);
    if touchbar_on {
        touchbar::present();
    }
    if menubar_on {
        menubar::lyrics::set_presented(true);
    }
}

// hide the bar (or fold menu bar line back to ♪): close button or SIGUSR2
pub(crate) fn minimize() {
    let (touchbar_on, menubar_on) = set_presented(false);
    if touchbar_on {
        touchbar::minimize();
    }
    if menubar_on {
        menubar::lyrics::set_presented(false);
    }
}

fn set_presented(presented: bool) -> (bool, bool) {
    let mut guard = lock_or_recover(&DISPLAY);
    let Some(display) = guard.as_mut() else {
        return (false, false);
    };
    display.presented = presented;
    (display.touchbar_shown, display.menubar)
}

// advance the sweep on active displays
pub(crate) fn refresh_lyrics() {
    let (_installed, touchbar_shown, menubar_on) = flags();
    if touchbar_shown {
        touchbar::refresh_lyrics();
    }
    if menubar_on {
        menubar::lyrics::refresh();
    }
}

// anything for the lyric timer to do?
pub(crate) fn needs_lyric_animation() -> bool {
    let (_installed, touchbar_shown, menubar_on) = flags();
    (touchbar_shown && touchbar::needs_lyric_animation())
        || (menubar_on && menubar::lyrics::needs_animation())
}

// tear down displays on quit, safe to call twice
pub(crate) fn shutdown() {
    touchbar::dismiss();
    lock_or_recover(&DISPLAY).take();
}

#[cfg(test)]
mod tests {
    use super::{effective_choice, resolve};
    use crate::config::DisplayChoice;

    #[test]
    fn auto_uses_the_touch_bar_when_present_and_the_menu_bar_otherwise() {
        assert_eq!(resolve(DisplayChoice::Auto, true), (true, false));
        assert_eq!(resolve(DisplayChoice::Auto, false), (false, true));
    }

    #[test]
    fn explicit_choices_map_to_outputs() {
        assert_eq!(resolve(DisplayChoice::MenuBar, true), (false, true));
        assert_eq!(resolve(DisplayChoice::MenuBar, false), (false, true));
        assert_eq!(resolve(DisplayChoice::TouchBar, true), (true, false));
        assert_eq!(resolve(DisplayChoice::Both, true), (true, true));
    }

    #[test]
    fn touch_bar_without_hardware_falls_back_to_the_menu_bar() {
        assert_eq!(resolve(DisplayChoice::TouchBar, false), (false, true));
        assert_eq!(resolve(DisplayChoice::Both, false), (false, true));
    }

    #[test]
    fn effective_choice_matches_the_active_outputs() {
        assert_eq!(effective_choice(false, true), DisplayChoice::MenuBar);
        assert_eq!(effective_choice(true, false), DisplayChoice::TouchBar);
        assert_eq!(effective_choice(true, true), DisplayChoice::Both);
    }
}

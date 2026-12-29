//! Routes now-playing, lyric, and playback state to the active displays.
//!
//! The Touch Bar and the menu bar are both optional: `--display` (or the menu
//! bar Display submenu) picks which one shows lyrics, and a missing Touch Bar
//! (or one whose private API fails to load) falls back to the menu bar.

use std::sync::Mutex;

use crate::app;
use crate::config::{DisplayChoice, APP_NAME};
use crate::lyrics::{self, Lookup, LyricsStatus};
use crate::menubar;
use crate::now_playing::{self, TimingSample, Track};
use crate::objc::Id;
use crate::settings;
use crate::sync::lock_or_recover;
use crate::touchbar;

struct Display {
    touchbar: bool,
    menubar: bool,
    /// False once the Touch Bar probe or install fails, so the Display menu
    /// knows to disable those choices.
    has_touchbar: bool,
    presented: bool,
    duration: f64,
    idle_text: String,
    track: Option<Track>,
    timing: Option<TimingSample>,
    status: LyricsStatus,
}

static DISPLAY: Mutex<Option<Display>> = Mutex::new(None);

/// `(touchbar, menubar)` outputs for a choice, given whether this Mac has a
/// Touch Bar. A requested Touch Bar on a Mac without one falls back to the
/// menu bar.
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

fn effective_choice(touchbar: bool, menubar: bool) -> DisplayChoice {
    match (touchbar, menubar) {
        (true, true) => DisplayChoice::Both,
        (true, false) => DisplayChoice::TouchBar,
        _ => DisplayChoice::MenuBar,
    }
}

fn outputs() -> (bool, bool) {
    lock_or_recover(&DISPLAY)
        .as_ref()
        .map(|display| (display.touchbar, display.menubar))
        .unwrap_or((false, false))
}

/// Sets up the chosen displays on launch.
pub(crate) fn start(choice: DisplayChoice, delegate: Id, idle_text: &str, status_button: Id) {
    let has_touchbar = touchbar::available();
    let (want_touchbar, mut want_menubar) = resolve(choice, has_touchbar);
    if matches!(choice, DisplayChoice::TouchBar | DisplayChoice::Both) && !has_touchbar {
        eprintln!("{APP_NAME}: no Touch Bar found; showing lyrics in the menu bar");
    }

    let mut touchbar_active = false;
    let mut usable = has_touchbar;
    if want_touchbar {
        match touchbar::install(delegate, idle_text) {
            Ok(()) => touchbar_active = true,
            Err(message) => {
                eprintln!("{APP_NAME}: {message}; showing lyrics in the menu bar");
                usable = false;
                want_menubar = true;
            }
        }
    }
    let menubar_active = want_menubar || (want_touchbar && !touchbar_active);
    let effective = effective_choice(touchbar_active, menubar_active);

    menubar::lyrics::install(status_button);
    menubar::lyrics::set_enabled(menubar_active);
    menubar::lyrics::set_presented(true);

    *lock_or_recover(&DISPLAY) = Some(Display {
        touchbar: touchbar_active,
        menubar: menubar_active,
        has_touchbar: usable,
        presented: true,
        duration: 0.0,
        idle_text: idle_text.to_owned(),
        track: None,
        timing: None,
        status: LyricsStatus::Idle,
    });

    if touchbar_active {
        touchbar::present();
    }
    menubar::set_display_menu_state(effective, usable);

    match (touchbar_active, menubar_active) {
        (true, true) => eprintln!(
            "{APP_NAME}: showing now playing + lyrics on the Touch Bar and the menu bar"
        ),
        (true, false) => eprintln!(
            "{APP_NAME}: showing now playing + lyrics on the Touch Bar (tap: play/pause, swipe: previous/next, ✕ closes; ♪ in the menu bar to quit)"
        ),
        _ => eprintln!("{APP_NAME}: showing now playing + lyrics in the menu bar"),
    }
}

/// Switches the active outputs from the menu bar Display submenu and saves
/// the choice for the next launch.
pub(crate) fn select(choice: DisplayChoice) {
    let snapshot = {
        let guard = lock_or_recover(&DISPLAY);
        let Some(display) = guard.as_ref() else {
            return;
        };
        (
            display.touchbar,
            display.menubar,
            display.has_touchbar,
            display.presented,
            display.idle_text.clone(),
            display.track.clone(),
            display.timing,
            display.status.clone(),
        )
    };
    let (
        current_touchbar,
        current_menubar,
        has_touchbar,
        presented,
        idle_text,
        track,
        timing,
        status,
    ) = snapshot;
    let (want_touchbar, mut want_menubar) = resolve(choice, has_touchbar);
    let mut usable = has_touchbar;
    let mut touchbar_active = current_touchbar;

    if want_touchbar {
        if current_touchbar {
            if presented {
                touchbar::present();
            }
        } else {
            match touchbar::install(app::delegate(), &idle_text) {
                Ok(()) => {
                    touchbar_active = true;
                    replay_touchbar(track.as_ref(), timing, &status);
                    if presented {
                        touchbar::present();
                    }
                }
                Err(message) => {
                    eprintln!("{APP_NAME}: {message}; showing lyrics in the menu bar");
                    usable = false;
                    want_menubar = true;
                }
            }
        }
    } else if current_touchbar {
        touchbar::dismiss();
        touchbar_active = false;
    }

    menubar::lyrics::set_enabled(want_menubar);
    if want_menubar {
        if !current_menubar {
            replay_menubar(track.as_ref(), timing, &status);
        }
        menubar::lyrics::set_presented(presented);
    }

    let effective = effective_choice(touchbar_active, want_menubar);
    if let Some(display) = lock_or_recover(&DISPLAY).as_mut() {
        display.touchbar = touchbar_active;
        display.menubar = want_menubar;
        display.has_touchbar = usable;
    }
    menubar::set_display_menu_state(effective, usable);
    settings::save_display(effective);
}

fn replay_touchbar(track: Option<&Track>, timing: Option<TimingSample>, status: &LyricsStatus) {
    if let Some(track) = track {
        touchbar::set_now_playing(track);
    }
    if let Some(sample) = timing {
        touchbar::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
    }
    touchbar::set_lyrics_status(status.clone());
}

fn replay_menubar(track: Option<&Track>, timing: Option<TimingSample>, status: &LyricsStatus) {
    if let Some(track) = track {
        menubar::lyrics::set_now_playing(track);
    }
    if let Some(sample) = timing {
        menubar::lyrics::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
    }
    menubar::lyrics::set_lyrics_status(status.clone());
}

/// Applies new now-playing frames and lyric results on the main-loop tick.
pub(crate) fn tick() {
    let update = now_playing::take_update();
    if let Some(sample) = update.timing {
        let outputs = {
            let mut guard = lock_or_recover(&DISPLAY);
            match guard.as_mut() {
                Some(display) => {
                    display.duration = sample.timing.duration;
                    display.timing = Some(sample);
                    (display.touchbar, display.menubar)
                }
                None => (false, false),
            }
        };
        if outputs.0 {
            touchbar::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
        }
        if outputs.1 {
            menubar::lyrics::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
        }
    }
    if let Some(track) = update.track {
        let (outputs, duration) = {
            let mut guard = lock_or_recover(&DISPLAY);
            match guard.as_mut() {
                Some(display) => {
                    display.track = Some(track.clone());
                    ((display.touchbar, display.menubar), display.duration)
                }
                None => ((false, false), 0.0),
            }
        };
        if outputs.0 {
            touchbar::set_now_playing(&track);
        }
        if outputs.1 {
            menubar::lyrics::set_now_playing(&track);
        }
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
    if outputs().0 {
        touchbar::refresh_playback_time();
    }
}

fn set_lyrics_status(status: LyricsStatus) {
    let outputs = {
        let mut guard = lock_or_recover(&DISPLAY);
        match guard.as_mut() {
            Some(display) => {
                display.status = status.clone();
                (display.touchbar, display.menubar)
            }
            None => (false, false),
        }
    };
    match outputs {
        (true, true) => {
            touchbar::set_lyrics_status(status.clone());
            menubar::lyrics::set_lyrics_status(status);
        }
        (true, false) => touchbar::set_lyrics_status(status),
        (false, true) => menubar::lyrics::set_lyrics_status(status),
        (false, false) => {}
    }
}

/// Shows the bar (first launch, strip button, app reopen, or `SIGUSR1`).
pub(crate) fn present() {
    let (touchbar_on, menubar_on) = set_presented(true);
    if touchbar_on {
        touchbar::present();
    }
    if menubar_on {
        menubar::lyrics::set_presented(true);
    }
}

/// Hides the bar or, in the menu bar, collapses the lyric line back to `♪`
/// (close button or `SIGUSR2`).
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
    (display.touchbar, display.menubar)
}

/// Advances the sweep at 60 fps on whichever displays are active.
pub(crate) fn refresh_lyrics() {
    let (touchbar_on, menubar_on) = outputs();
    if touchbar_on {
        touchbar::refresh_lyrics();
    }
    if menubar_on {
        menubar::lyrics::refresh();
    }
}

/// Whether the 60 fps lyric timer has work to do right now.
pub(crate) fn needs_lyric_animation() -> bool {
    let (touchbar_on, menubar_on) = outputs();
    (touchbar_on && touchbar::needs_lyric_animation())
        || (menubar_on && menubar::lyrics::needs_animation())
}

/// Tears down the displays on quit. Idempotent.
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

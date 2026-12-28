//! AppKit application lifecycle and glue between signals, Touch Bar actions,
//! now-playing updates, and the `touchbar` module.

use std::ffi::CStr;
use std::ptr::{self, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Mutex;

use crate::config::{APP_NAME, DEFAULT_IDLE_TEXT};
use crate::lyrics::{self, Lookup, LyricsStatus};
use crate::now_playing::{self, MediaCommand};
use crate::objc::{self, bool_from_c, c_bool, class, msg, sel, Id, Imp};
use crate::signals;
use crate::sync::lock_or_recover;
use crate::touchbar;

const APP_DELEGATE_CLASS: &CStr = c"LyricelleAppDelegate";
const ACTIVATION_POLICY_ACCESSORY: i64 = 1;
const MAIN_LOOP_TICK: f64 = 0.1;
/// 60 fps lyric animation tick.
const LYRIC_TICK: f64 = 1.0 / 60.0;

/// NSGestureRecognizerState.ended / .recognized (same raw value).
const GESTURE_STATE_ENDED: i64 = 3;
/// Minimum horizontal travel before a pan counts as a swipe.
const SWIPE_THRESHOLD: f64 = 20.0;

/// Objective-C method encoding for
/// `- (BOOL)applicationShouldHandleReopen:(NSApplication *)sender hasVisibleWindows:(BOOL)flag`.
#[cfg(target_arch = "aarch64")]
const REOPEN_ENCODING: &CStr = c"B@:@B";
#[cfg(not(target_arch = "aarch64"))]
const REOPEN_ENCODING: &CStr = c"c@:@c";

static DELEGATE: AtomicPtr<objc::ObjcObject> = AtomicPtr::new(ptr::null_mut());
static LYRIC_TIMER: AtomicPtr<objc::ObjcObject> = AtomicPtr::new(ptr::null_mut());
static STARTUP_IDLE_TEXT: Mutex<Option<String>> = Mutex::new(None);
/// Track length from the newest timing frame, used when a track arrives so
/// lyric matching can use the duration.
static CURRENT_DURATION: Mutex<f64> = Mutex::new(0.0);

/// Runs the AppKit event loop until the app is asked to terminate.
///
/// # Safety
/// Must be called on the main thread, and only once per process.
pub(crate) unsafe fn run(idle_text: String) -> Result<(), String> {
    signals::install();

    // The pool is drained only at exit; setup objects stay alive for the run.
    let pool = msg!(Id, (), class(c"NSAutoreleasePool"), c"new");
    let app = msg!(Id, (), class(c"NSApplication"), c"sharedApplication");
    if app.is_null() {
        return Err("could not create NSApplication".into());
    }

    let delegate_class = make_delegate_class()?;
    let delegate = msg!(Id, (), msg!(Id, (), delegate_class, c"alloc"), c"init");
    if delegate.is_null() {
        return Err("could not create the app delegate".into());
    }
    DELEGATE.store(delegate, Ordering::Release);
    *lock_or_recover(&STARTUP_IDLE_TEXT) = Some(idle_text);

    // Accessory policy: no Dock icon or menu bar, but still able to own Touch
    // Bar items. The bundle's LSUIElement already sets this; the call also
    // covers running a bare binary.
    let _policy_set = msg!(
        objc::Bool,
        (i64),
        app,
        c"setActivationPolicy:",
        ACTIVATION_POLICY_ACCESSORY
    );

    msg!((), (Id), app, c"setDelegate:", delegate);
    msg!((), (), app, c"run");

    // Also done in `applicationWillTerminate:`; both calls are idempotent.
    touchbar::dismiss();
    now_playing::stop();
    msg!((), (), pool, c"drain");
    Ok(())
}

fn delegate() -> Id {
    DELEGATE.load(Ordering::Acquire)
}

unsafe fn stop_app() {
    let app = msg!(Id, (), class(c"NSApplication"), c"sharedApplication");
    msg!((), (Id), app, c"terminate:", null_mut());
}

/// Polls signal flags and now-playing updates and applies them on the main thread.
unsafe extern "C" fn on_main_loop_tick(_this: Id, _cmd: objc::Sel, _timer: Id) {
    if signals::take_stop_request() {
        stop_app();
        return;
    }
    if signals::take_close_request() {
        touchbar::minimize();
    }
    if signals::take_open_request() {
        touchbar::present();
    }
    let update = now_playing::take_update();
    if let Some(sample) = update.timing {
        *lock_or_recover(&CURRENT_DURATION) = sample.timing.duration;
        touchbar::set_playback_timing(sample.timing, sample.observed_at, sample.transit);
    }
    if let Some(track) = update.track {
        touchbar::set_now_playing(&track);
        let duration = *lock_or_recover(&CURRENT_DURATION);
        match lyrics::request(&track, duration) {
            Lookup::Started => touchbar::set_lyrics_status(LyricsStatus::Loading),
            Lookup::Ready(status) => touchbar::set_lyrics_status(status),
            Lookup::Unchanged => {}
        }
    }
    if let Some(status) = lyrics::take_update() {
        touchbar::set_lyrics_status(status);
    }
    lyrics::maybe_retry();
    touchbar::refresh_playback_time();
    set_lyric_timer_running(touchbar::needs_lyric_animation());
    crate::menubar::show_pending_notice();
}

/// Main-thread timer for the lyric sweep, dots, marquee, and transitions.
unsafe extern "C" fn on_lyric_tick(_this: Id, _cmd: objc::Sel, _timer: Id) {
    touchbar::refresh_lyrics();
}

/// Starts or stops the 60 fps lyric timer so idle, paused, or minimized states
/// do not keep waking the main run loop 60 times a second.
unsafe fn set_lyric_timer_running(running: bool) {
    let current = LYRIC_TIMER.load(Ordering::Relaxed);
    if running {
        if !current.is_null() {
            return;
        }
        let fire_date = msg!(Id, (), msg!(Id, (), class(c"NSDate"), c"alloc"), c"init");
        let timer = msg!(
            Id,
            (Id, f64, Id, objc::Sel, Id, objc::Bool),
            msg!(Id, (), class(c"NSTimer"), c"alloc"),
            c"initWithFireDate:interval:target:selector:userInfo:repeats:",
            fire_date,
            LYRIC_TICK,
            delegate(),
            sel(c"onLyricTick:"),
            null_mut(),
            c_bool(true)
        );
        if !fire_date.is_null() {
            msg!((), (), fire_date, c"release");
        }
        let run_loop = msg!(Id, (), class(c"NSRunLoop"), c"mainRunLoop");
        if timer.is_null() || run_loop.is_null() {
            if !timer.is_null() {
                msg!((), (), timer, c"release");
            }
            eprintln!("{APP_NAME}: could not start the lyric animation timer");
            return;
        }
        msg!(
            (),
            (Id, Id),
            run_loop,
            c"addTimer:forMode:",
            timer,
            objc::NSRunLoopCommonModes
        );
        LYRIC_TIMER.store(timer, Ordering::Relaxed);
    } else if !current.is_null() {
        LYRIC_TIMER.store(null_mut(), Ordering::Relaxed);
        msg!((), (), current, c"invalidate");
        msg!((), (), current, c"release");
    }
}

/// Touch Bar "♪" strip button action, also used by the menu bar "Show" item.
unsafe extern "C" fn show_bar(_this: Id, _cmd: objc::Sel, _sender: Id) {
    touchbar::present();
}

/// Touch Bar "✕" button action.
unsafe extern "C" fn close_bar(_this: Id, _cmd: objc::Sel, _sender: Id) {
    touchbar::minimize();
}

/// Menu bar "Quit Lyricelle" action.
unsafe extern "C" fn quit_app(_this: Id, _cmd: objc::Sel, _sender: Id) {
    stop_app();
}

/// Menu bar "Check for Updates…" action.
unsafe extern "C" fn check_for_updates(_this: Id, _cmd: objc::Sel, _sender: Id) {
    crate::update::spawn_manual_check();
}

/// Opening the app again (for example from Finder) brings the bar back.
unsafe extern "C" fn application_should_handle_reopen(
    _this: Id,
    _cmd: objc::Sel,
    _sender: Id,
    _has_visible_windows: objc::Bool,
) -> objc::Bool {
    touchbar::present();
    c_bool(true)
}

/// Maps a horizontal pan to a media command in the finger's direction.
pub(crate) fn swipe_command(translation_x: f64) -> Option<MediaCommand> {
    if translation_x >= SWIPE_THRESHOLD {
        Some(MediaCommand::Next)
    } else if translation_x <= -SWIPE_THRESHOLD {
        Some(MediaCommand::Previous)
    } else {
        None
    }
}

fn send_media_command(command: MediaCommand) {
    if !now_playing::send_command(command) {
        eprintln!("{APP_NAME}: playback helper is not running; command ignored");
    }
}

/// Touch Bar pan gesture action: swipe right skips, swipe left goes back.
unsafe extern "C" fn media_pan(_this: Id, _cmd: objc::Sel, sender: Id) {
    let state: i64 = msg!(i64, (), sender, c"state");
    if state != GESTURE_STATE_ENDED {
        return;
    }
    let translation: objc::CGPoint = msg!(
        objc::CGPoint,
        (Id),
        sender,
        c"translationInView:",
        null_mut()
    );
    if let Some(command) = swipe_command(translation.x) {
        send_media_command(command);
    }
}

/// Touch Bar tap gesture action: toggles play/pause.
unsafe extern "C" fn media_tap(_this: Id, _cmd: objc::Sel, sender: Id) {
    let state: i64 = msg!(i64, (), sender, c"state");
    if state == GESTURE_STATE_ENDED {
        send_media_command(MediaCommand::TogglePlayPause);
    }
}

unsafe extern "C" fn did_finish_launching(_this: Id, _cmd: objc::Sel, _notification: Id) {
    let idle_text = lock_or_recover(&STARTUP_IDLE_TEXT)
        .take()
        .unwrap_or_else(|| DEFAULT_IDLE_TEXT.to_owned());

    if let Err(message) = touchbar::install(delegate(), &idle_text) {
        eprintln!("{APP_NAME}: {message}");
        stop_app();
        return;
    }

    crate::menubar::install_status_item(delegate());

    // Common modes keep the clock running while a gesture is tracked or an
    // alert is open.
    let run_loop = msg!(Id, (), class(c"NSRunLoop"), c"mainRunLoop");
    let timer = msg!(
        Id,
        (f64, Id, objc::Sel, Id, objc::Bool),
        class(c"NSTimer"),
        c"timerWithTimeInterval:target:selector:userInfo:repeats:",
        MAIN_LOOP_TICK,
        delegate(),
        sel(c"onMainLoopTick:"),
        null_mut(),
        c_bool(true)
    );
    if !timer.is_null() && !run_loop.is_null() {
        msg!(
            (),
            (Id, Id),
            run_loop,
            c"addTimer:forMode:",
            timer,
            objc::NSRunLoopCommonModes
        );
    } else {
        eprintln!("{APP_NAME}: could not start the main-loop timer");
    }

    // The 60 fps lyric timer is started and invalidated on demand by
    // `set_lyric_timer_running` from the main-loop tick.

    touchbar::present();

    if let Err(message) = now_playing::start() {
        eprintln!("{APP_NAME}: {message}");
    }

    crate::update::spawn_check();

    eprintln!(
        "{APP_NAME}: showing now playing + lyrics on the Touch Bar (tap: play/pause, swipe: previous/next, ✕ closes; ♪ in the menu bar to quit)"
    );
}

unsafe extern "C" fn will_terminate(_this: Id, _cmd: objc::Sel, _notification: Id) {
    touchbar::dismiss();
    lyrics::stop();
    now_playing::stop();
}

/// Creates the Objective-C delegate class that receives AppKit and Touch Bar
/// callbacks. All methods take one object argument and return void.
unsafe fn make_delegate_class() -> Result<Id, String> {
    let existing = class(APP_DELEGATE_CLASS);
    if !existing.is_null() {
        return Ok(existing);
    }

    let cls = objc::objc_allocateClassPair(class(c"NSObject"), APP_DELEGATE_CLASS.as_ptr(), 0);
    if cls.is_null() {
        return Err("could not allocate the app delegate class".into());
    }

    let methods: [(&CStr, Imp); 10] = [
        (
            c"applicationDidFinishLaunching:",
            did_finish_launching as *const () as Imp,
        ),
        (
            c"applicationWillTerminate:",
            will_terminate as *const () as Imp,
        ),
        (c"showBar:", show_bar as *const () as Imp),
        (c"closeBar:", close_bar as *const () as Imp),
        (c"quitApp:", quit_app as *const () as Imp),
        (c"checkForUpdates:", check_for_updates as *const () as Imp),
        (c"onMainLoopTick:", on_main_loop_tick as *const () as Imp),
        (c"onLyricTick:", on_lyric_tick as *const () as Imp),
        (c"mediaPan:", media_pan as *const () as Imp),
        (c"mediaTap:", media_tap as *const () as Imp),
    ];

    let encoding = c"v@:@";

    for (name, implementation) in methods {
        let added = objc::class_addMethod(cls, sel(name), implementation, encoding.as_ptr());
        if !bool_from_c(added) {
            return Err(format!(
                "could not add Objective-C method {}",
                name.to_string_lossy()
            ));
        }
    }

    let reopen_name = c"applicationShouldHandleReopen:hasVisibleWindows:";
    let added = objc::class_addMethod(
        cls,
        sel(reopen_name),
        application_should_handle_reopen as *const () as Imp,
        REOPEN_ENCODING.as_ptr(),
    );
    if !bool_from_c(added) {
        return Err(format!(
            "could not add Objective-C method {}",
            reopen_name.to_string_lossy()
        ));
    }

    objc::objc_registerClassPair(cls);
    Ok(cls)
}

#[cfg(test)]
mod tests {
    use super::swipe_command;
    use crate::now_playing::MediaCommand;

    #[test]
    fn swipe_right_skips_forward() {
        assert_eq!(swipe_command(20.0), Some(MediaCommand::Next));
        assert_eq!(swipe_command(80.0), Some(MediaCommand::Next));
    }

    #[test]
    fn swipe_left_goes_back() {
        assert_eq!(swipe_command(-20.0), Some(MediaCommand::Previous));
        assert_eq!(swipe_command(-80.0), Some(MediaCommand::Previous));
    }

    #[test]
    fn small_movements_are_not_swipes() {
        assert_eq!(swipe_command(0.0), None);
        assert_eq!(swipe_command(19.9), None);
        assert_eq!(swipe_command(-19.9), None);
    }
}

//! Touch Bar presentation layer.
//!
//! Owns the single full-width system-modal bar: now-playing block on the left,
//! sweeping lyrics in the middle, elapsed/total time and a close button on the
//! right. No Objective-C pointers leak out of this module.

mod awake;
mod backlight;
mod build;
mod dfr;
mod lyrics;
mod private;
mod time;
mod track;

use std::sync::Mutex;
use std::time::Instant;

use crate::lyrics::LyricsStatus;
use crate::now_playing::{PlaybackTiming, Track};
use crate::objc::Id;
use crate::sync::lock_or_recover;

use build::{build_state, set_label_text};
use private::PrivateApi;
use time::{format_progress, TimeAnchor};
use track::apply_now_playing;

// Stable Touch Bar item identifiers; changing them orphans the system's saved
// item state.
const STRIP_IDENTIFIER: &str = "com.lyricelle.touchbar.strip";
const MAIN_IDENTIFIER: &str = "com.lyricelle.touchbar.main";
const ESCAPE_IDENTIFIER: &str = "com.lyricelle.touchbar.escape";

const STRIP_BUTTON_TITLE: &str = "♪";
const STRIP_BUTTON_ACCESSIBILITY_LABEL: &str = "Open Lyricelle";
const CLOSE_BUTTON_TITLE: &str = "✕";
const CLOSE_BUTTON_ACCESSIBILITY_LABEL: &str = "Close Touch Bar display";
const GESTURE_AREA_ACCESSIBILITY_LABEL: &str =
    "Now playing. Tap to play or pause, swipe right for the next track, swipe left for the previous track.";
const ARTWORK_PLACEHOLDER: &str = "♪";

const BAR_HEIGHT: f64 = 30.0;
const STRIP_BUTTON_WIDTH: f64 = 56.0;
const STRIP_FONT_SIZE: f64 = 19.0;
const CLOSE_FONT_SIZE: f64 = 14.0;
const CLOSE_BEVEL_WHITE: f64 = 0.2;

// One custom item spans the bar between the small system margins. The gesture
// surface fills everything left of the close button.
const BAR_CONTENT_WIDTH: f64 = 980.0;
const CLOSE_BUTTON_WIDTH: f64 = 72.0;
const CLOSE_BUTTON_X: f64 = BAR_CONTENT_WIDTH - CLOSE_BUTTON_WIDTH;
const GESTURE_AREA_WIDTH: f64 = CLOSE_BUTTON_X;

// Far-left now-playing block: 26 pt cover box, 8 pt gap, dynamic text block.
const ARTWORK_X: f64 = 0.0;
const ARTWORK_SIZE: f64 = 26.0;
const ARTWORK_TOP: f64 = 2.0;
const ARTWORK_CORNER_RADIUS: f64 = 5.0;
const ARTWORK_BORDER_WIDTH: f64 = 0.5;
const ARTWORK_BG_WHITE: f64 = 0.16;
const ARTWORK_BORDER_WHITE: f64 = 0.45;
const ARTWORK_BORDER_ALPHA: f64 = 0.6;
const NOW_TEXT_X: f64 = ARTWORK_X + 34.0;
const NOW_TEXT_MAX_WIDTH: f64 = 300.0;
/// Extra width for NSTextField's cell padding beyond `sizeWithAttributes:`.
const NOW_TEXT_EXTRA_WIDTH: f64 = 20.0;
const TITLE_TOP: f64 = 14.0;
const TITLE_HEIGHT: f64 = 15.0;
const ARTIST_BOTTOM: f64 = 0.0;
const ARTIST_HEIGHT: f64 = 14.0;
const TITLE_FONT_SIZE: f64 = 13.0;
const ARTIST_FONT_SIZE: f64 = 11.0;
const PLACEHOLDER_FONT_SIZE: f64 = 15.0;

// Playback time (`0:15 / 3:42`), right-aligned left of the close button and
// inside the gesture surface.
const TIME_LABEL_WIDTH: f64 = 88.0;
const TIME_LABEL_RIGHT_GAP: f64 = 10.0;
const TIME_LABEL_X: f64 = CLOSE_BUTTON_X - TIME_LABEL_RIGHT_GAP - TIME_LABEL_WIDTH;
const TIME_LABEL_Y: f64 = 6.0;
const TIME_LABEL_HEIGHT: f64 = 18.0;
const TIME_FONT_SIZE: f64 = 12.0;
const TIME_FONT_WEIGHT_REGULAR: f64 = 0.0;
const TIME_TEXT_WHITE: f64 = 0.72;

// Fallback lyric region before the first track sets the real title/artist width.
const LYRIC_GAP: f64 = 8.0;
const LYRIC_RIGHT_GAP: f64 = 8.0;
const LYRIC_RIGHT: f64 = TIME_LABEL_X - LYRIC_RIGHT_GAP;
const LYRIC_X: f64 = NOW_TEXT_X + NOW_TEXT_MAX_WIDTH + LYRIC_GAP;
const LYRIC_WIDTH: f64 = LYRIC_RIGHT - LYRIC_X;
// Advances the lyric clock to offset Touch Bar render/scanout latency.
const LYRIC_SWEEP_LEAD_SECONDS: f64 = 0.28;

const ARTIST_TEXT_WHITE: f64 = 0.66;
const IDLE_TEXT_WHITE: f64 = 0.62;
const PLACEHOLDER_TEXT_WHITE: f64 = 0.9;
const ALPHA_ONE: f64 = 1.0;

// NSTouchTypeMaskDirect; recognizers default to an empty touch mask before macOS 27.
const TOUCH_TYPE_DIRECT: u64 = 1;
const ONE_TOUCH: i64 = 1;

// NSTextAlignment / NSLineBreakMode / NSImageScaling constants.
const ALIGN_LEFT: i64 = 0;
const ALIGN_RIGHT: i64 = 1;
const ALIGN_CENTER: i64 = 2;
// NSLineBreakByTruncatingTail is 4 on macOS (3 is TruncatingHead).
const LINE_BREAK_TRUNCATE_TAIL: i64 = 4;
const IMAGE_SCALE_AXES_INDEPENDENTLY: i64 = 1;

/// Handles to the live Touch Bar views; access is serialized through `STATE`.
#[derive(Clone, Copy)]
struct State {
    api: PrivateApi,
    bar: Id,
    strip_item: Id,
    strip_identifier: Id,
    artwork_view: Id,
    artwork_placeholder: Id,
    title_label: Id,
    artist_label: Id,
    title_font: Id,
    artist_font: Id,
    time_label: Id,
    /// Owned NSString shown when no track is playing.
    idle_text: Id,
}

// The pointers are only dereferenced on the main thread while `STATE` is held.
unsafe impl Send for State {}

static STATE: Mutex<Option<State>> = Mutex::new(None);

struct TimeDisplay {
    anchor: Option<TimeAnchor>,
    shown: String,
}

static TIME: Mutex<TimeDisplay> = Mutex::new(TimeDisplay {
    anchor: None,
    shown: String::new(),
});

fn state() -> Option<State> {
    *lock_or_recover(&STATE)
}

/// Builds and registers the Touch Bar UI.
///
/// `delegate` must implement `-showBar:`, `-closeBar:`, `-mediaPan:`, and
/// `-mediaTap:`.
pub(crate) fn install(delegate: Id, idle_text: &str) -> Result<(), String> {
    let api = PrivateApi::load()?;
    let new_state = unsafe { build_state(api, delegate, idle_text) };

    {
        let mut guard = lock_or_recover(&STATE);
        if guard.is_some() {
            return Err("the Touch Bar is already installed".into());
        }
        *guard = Some(new_state);
    }

    api.set_close_box_visible(false);
    api.add_tray_item(new_state.strip_item);
    api.set_strip_presence(new_state.strip_identifier, true);

    set_now_playing(&Track::default());
    Ok(())
}

/// Updates the far-left block with a new track. An empty track shows the idle
/// text and clears the time label.
pub(crate) fn set_now_playing(track: &Track) {
    let Some(s) = state() else {
        return;
    };
    unsafe {
        apply_now_playing(&s, track);
    }
    if track.title.is_empty() {
        clear_playback_time();
    }
    refresh_lyrics();
}

/// Starts a new playback-timing anchor. `observed_at` is when the reader thread
/// received the frame.
pub(crate) fn set_playback_timing(timing: PlaybackTiming, observed_at: Instant) {
    let now = Instant::now();
    let mut display = lock_or_recover(&TIME);
    display.anchor =
        (timing.elapsed.is_finite() && timing.duration.is_finite() && timing.rate.is_finite())
            .then_some(TimeAnchor {
                timing,
                captured_at: observed_at.min(now),
            });
    drop(display);
    refresh_playback_time();
    refresh_lyrics();
}

/// Extrapolated playback position and track duration; elapsed is `None` while idle.
fn clock_state(now: Instant) -> (Option<f64>, f64) {
    let display = lock_or_recover(&TIME);
    let Some(anchor) = display.anchor else {
        return (None, 0.0);
    };
    let elapsed = anchor.timing.elapsed
        + anchor.timing.rate
            * now
                .saturating_duration_since(anchor.captured_at)
                .as_secs_f64();
    if !elapsed.is_finite() {
        return (None, 0.0);
    }
    let duration = if anchor.timing.duration.is_finite() && anchor.timing.duration > 0.0 {
        anchor.timing.duration
    } else {
        0.0
    };
    let elapsed = elapsed.max(0.0);
    let elapsed = if duration > 0.0 {
        elapsed.min(duration)
    } else {
        elapsed
    };
    (Some(elapsed), duration)
}

/// Replaces the lyric state (loading, fetched lyrics, unavailable, ...).
pub(crate) fn set_lyrics_status(status: LyricsStatus) {
    lyrics::set_status(status);
    refresh_lyrics();
}

/// Advances the sweep, dots, marquee, and transitions at 60 fps.
pub(crate) fn refresh_lyrics() {
    let now = Instant::now();
    let (elapsed, duration) = clock_state(now);
    lyrics::refresh(
        elapsed.map(|seconds| seconds + LYRIC_SWEEP_LEAD_SECONDS),
        duration,
        now,
    );
}

/// Re-renders the elapsed/total time label when its text changes.
pub(crate) fn refresh_playback_time() {
    awake::tick();
    let Some(s) = state() else {
        return;
    };
    let now = Instant::now();
    let text = {
        let mut display = lock_or_recover(&TIME);
        let new_text = match display.anchor {
            Some(anchor) => format_progress(
                &anchor.timing,
                now.saturating_duration_since(anchor.captured_at)
                    .as_secs_f64(),
            ),
            None => String::new(),
        };
        if new_text == display.shown {
            return;
        }
        display.shown.clone_from(&new_text);
        new_text
    };

    unsafe {
        set_label_text(s.time_label, &text);
    }
}

fn clear_playback_time() {
    {
        let mut display = lock_or_recover(&TIME);
        display.anchor = None;
    }
    refresh_playback_time();
}

/// Shows the bar (first launch, strip button, or `SIGUSR1`).
pub(crate) fn present() {
    if let Some(s) = state() {
        s.api.set_close_box_visible(false);
        s.api.present(s.bar, s.strip_identifier);
        // Re-assert presence in case the Touch Bar service restarted.
        s.api.set_strip_presence(s.strip_identifier, true);
        awake::start();
    }
}

/// Collapses the bar into its Control Strip button (close button or `SIGUSR2`).
pub(crate) fn minimize() {
    awake::stop();
    if let Some(s) = state() {
        s.api.minimize(s.bar);
        s.api.set_strip_presence(s.strip_identifier, true);
    }
}

/// Removes the modal bar and the Control Strip item. Idempotent.
pub(crate) fn dismiss() {
    awake::stop();
    let current = {
        let mut guard = lock_or_recover(&STATE);
        guard.take()
    };

    if let Some(s) = current {
        s.api.dismiss(s.bar);
        s.api.set_strip_presence(s.strip_identifier, false);
        s.api.remove_tray_item(s.strip_item);
    }

    let mut display = lock_or_recover(&TIME);
    display.anchor = None;
    display.shown.clear();
    drop(display);
    lyrics::reset();
}

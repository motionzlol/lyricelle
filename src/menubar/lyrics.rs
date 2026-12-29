//! Lyric line rendered into the menu bar status item button.
//!
//! Used when lyrics are shown in the menu bar: either asked for with
//! `--display`, or because the Mac has no Touch Bar. The status button keeps
//! its menu; only its attributed title changes between the `♪` icon, status
//! text, and the current line with the sung part colored bright.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::lyrics::{sweep_position, ActiveContent, LyricsStatus};
use crate::now_playing::{PlaybackTiming, Track};
use crate::objc::{self, class, msg, Id};
use crate::sync::lock_or_recover;

const FONT_SIZE: f64 = 13.0;
/// Widest the lyric text may get before it scrolls.
const MAX_WIDTH: f64 = 220.0;
/// Fraction of the window left of the sweep head while a long line scrolls.
const HORIZONTAL_FOCUS: f64 = 0.62;
/// Minimum gap between redraws while the sweep is moving.
const REDRAW_INTERVAL: Duration = Duration::from_millis(33);

const SYMBOL: &str = "♪";
const STATUS_LOADING: &str = "Finding lyrics…";
const STATUS_UNAVAILABLE: &str = "No synced lyrics";
const STATUS_FAILED: &str = "Could not load lyrics";
const STATUS_INSTRUMENTAL: &str = "Instrumental";

struct TimeAnchor {
    timing: PlaybackTiming,
    captured_at: Instant,
}

/// Measured widths for one line, keyed by its text.
struct LineLayout {
    text: String,
    chars: Vec<char>,
    /// Width of the first `i` chars.
    prefix: Vec<f64>,
}

#[derive(PartialEq)]
enum Shown {
    Symbol,
    Status(&'static str),
    Line {
        text: String,
        start: usize,
        end: usize,
        bright: usize,
    },
}

struct MenubarLyrics {
    button: Id,
    attrs_bright: Id,
    attrs_dim: Id,
    anchor: Option<TimeAnchor>,
    status: LyricsStatus,
    has_track: bool,
    enabled: bool,
    presented: bool,
    layout: Option<LineLayout>,
    shown: Option<Shown>,
    last_draw: Option<Instant>,
}

// The AppKit pointers are only used on the main thread while `STATE` is held.
unsafe impl Send for MenubarLyrics {}

static STATE: Mutex<Option<MenubarLyrics>> = Mutex::new(None);

/// Takes over the status item button as the lyric display.
pub(crate) fn install(button: Id) {
    if button.is_null() {
        return;
    }
    let ui = unsafe {
        let font = msg!(Id, (f64), class(c"NSFont"), c"systemFontOfSize:", FONT_SIZE);
        let bright = msg!(Id, (), class(c"NSColor"), c"labelColor");
        let dim = msg!(Id, (), class(c"NSColor"), c"secondaryLabelColor");
        MenubarLyrics {
            button,
            attrs_bright: make_attributes(font, bright),
            attrs_dim: make_attributes(font, dim),
            anchor: None,
            status: LyricsStatus::Idle,
            has_track: false,
            enabled: false,
            presented: true,
            layout: None,
            shown: None,
            last_draw: None,
        }
    };
    let mut guard = lock_or_recover(&STATE);
    *guard = Some(ui);
    if let Some(ui) = guard.as_mut() {
        let now = Instant::now();
        ui.last_draw = Some(now);
        unsafe { draw(ui, now) };
    }
}

/// Whether the menu bar is one of the active lyric displays.
pub(crate) fn set_enabled(enabled: bool) {
    redraw_now(|ui, now| {
        ui.enabled = enabled;
        unsafe { draw(ui, now) };
    });
}

/// Updates whether the lyric display is expanded or collapsed to the icon.
pub(crate) fn set_presented(presented: bool) {
    redraw_now(|ui, now| {
        ui.presented = presented;
        unsafe { draw(ui, now) };
    });
}

/// An empty track shows the `♪` icon.
pub(crate) fn set_now_playing(track: &Track) {
    redraw_now(|ui, now| {
        ui.has_track = !track.title.is_empty();
        if !ui.has_track {
            ui.anchor = None;
        }
        unsafe { draw(ui, now) };
    });
}

/// Starts a new playback-timing anchor. `observed_at` is when the reader
/// thread received the frame and `transit` is how long it spent in transit.
pub(crate) fn set_playback_timing(timing: PlaybackTiming, observed_at: Instant, transit: Duration) {
    let now = Instant::now();
    let captured_at = observed_at
        .checked_sub(transit)
        .unwrap_or(observed_at)
        .min(now);
    redraw_now(|ui, now| {
        ui.anchor =
            (timing.elapsed.is_finite() && timing.duration.is_finite() && timing.rate.is_finite())
                .then_some(TimeAnchor {
                    timing,
                    captured_at,
                });
        unsafe { draw(ui, now) };
    });
}

/// Replaces the lyric state (loading, fetched lyrics, unavailable, ...).
pub(crate) fn set_lyrics_status(status: LyricsStatus) {
    redraw_now(|ui, now| {
        ui.status = status;
        ui.shown = None;
        unsafe { draw(ui, now) };
    });
}

/// Advances the sweep while playback is running; throttled to ~30 fps.
pub(crate) fn refresh() {
    let mut guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let now = Instant::now();
    if ui
        .last_draw
        .is_some_and(|at| now.saturating_duration_since(at) < REDRAW_INTERVAL)
    {
        return;
    }
    ui.last_draw = Some(now);
    unsafe { draw(ui, now) };
}

/// Whether 60 fps refresh ticks have work to do right now.
pub(crate) fn needs_animation() -> bool {
    let guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_ref() else {
        return false;
    };
    if !ui.enabled || !ui.presented || !ui.has_track {
        return false;
    }
    let playing = ui
        .anchor
        .as_ref()
        .is_some_and(|anchor| anchor.timing.rate.is_finite() && anchor.timing.rate > 0.0);
    playing && matches!(&ui.status, LyricsStatus::Ready(_))
}

fn redraw_now(draw_ui: impl FnOnce(&mut MenubarLyrics, Instant)) {
    let mut guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let now = Instant::now();
    ui.last_draw = Some(now);
    draw_ui(ui, now);
}

unsafe fn draw(ui: &mut MenubarLyrics, now: Instant) {
    if !ui.enabled || !ui.presented || !ui.has_track {
        show_symbol(ui);
        return;
    }
    let (text, sweep) = match &ui.status {
        LyricsStatus::Loading => return show_status(ui, STATUS_LOADING),
        LyricsStatus::Instrumental => return show_status(ui, STATUS_INSTRUMENTAL),
        LyricsStatus::Unavailable => return show_status(ui, STATUS_UNAVAILABLE),
        LyricsStatus::Failed => return show_status(ui, STATUS_FAILED),
        LyricsStatus::Idle => return show_symbol(ui),
        LyricsStatus::Ready(lyrics) => {
            let (elapsed, duration) = clock_state(ui.anchor.as_ref(), now);
            let Some(ActiveContent::Line(index)) = lyrics.active_content(elapsed, duration) else {
                return show_symbol(ui);
            };
            let Some(line) = lyrics.lines.get(index) else {
                return show_symbol(ui);
            };
            if line.text.is_empty() {
                return show_symbol(ui);
            }
            (line.text.clone(), sweep_position(line, elapsed))
        }
    };
    draw_line(ui, &text, sweep);
}

fn clock_state(anchor: Option<&TimeAnchor>, now: Instant) -> (f64, f64) {
    let Some(anchor) = anchor else {
        return (0.0, 0.0);
    };
    let elapsed = anchor.timing.elapsed
        + anchor.timing.rate
            * now
                .saturating_duration_since(anchor.captured_at)
                .as_secs_f64();
    if !elapsed.is_finite() {
        return (0.0, 0.0);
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
    (elapsed, duration)
}

unsafe fn draw_line(ui: &mut MenubarLyrics, text: &str, sweep: f64) {
    if ui.layout.as_ref().is_none_or(|layout| layout.text != text) {
        ui.layout = Some(build_layout(text, ui.attrs_bright));
    }
    let Some(layout) = ui.layout.as_ref() else {
        return;
    };
    let (start, end) = visible_range(&layout.prefix, sweep, MAX_WIDTH);
    let visible = end - start;
    let bright = (sweep.round() as isize - start as isize).clamp(0, visible as isize) as usize;
    let key = Shown::Line {
        text: text.to_owned(),
        start,
        end,
        bright,
    };
    if ui.shown.as_ref() == Some(&key) {
        return;
    }

    let bright_text: String = layout.chars[start..start + bright].iter().collect();
    let dim_text: String = layout.chars[start + bright..end].iter().collect();
    set_title(
        ui.button,
        ui.attrs_bright,
        &bright_text,
        ui.attrs_dim,
        &dim_text,
    );
    ui.shown = Some(key);
}

unsafe fn show_symbol(ui: &mut MenubarLyrics) {
    if ui.shown.as_ref() == Some(&Shown::Symbol) {
        return;
    }
    set_title(ui.button, ui.attrs_bright, SYMBOL, ui.attrs_dim, "");
    ui.shown = Some(Shown::Symbol);
}

unsafe fn show_status(ui: &mut MenubarLyrics, text: &'static str) {
    let key = Shown::Status(text);
    if ui.shown.as_ref() == Some(&key) {
        return;
    }
    set_title(ui.button, ui.attrs_bright, "", ui.attrs_dim, text);
    ui.shown = Some(key);
}

/// Sets the status button title with `bright` in the label color and `dim` in
/// the secondary label color.
unsafe fn set_title(button: Id, bright_attrs: Id, bright: &str, dim_attrs: Id, dim: &str) {
    let title = if bright.is_empty() {
        attributed_string(dim, dim_attrs)
    } else {
        let head = attributed_string(bright, bright_attrs);
        if !dim.is_empty() {
            let tail = attributed_string(dim, dim_attrs);
            msg!((), (Id), head, c"appendAttributedString:", tail);
            msg!((), (), tail, c"release");
        }
        head
    };
    msg!((), (Id), button, c"setAttributedTitle:", title);
    msg!((), (), title, c"release");
}

unsafe fn attributed_string(text: &str, attrs: Id) -> Id {
    let ns_text = objc::nsstring(text);
    let attributed = msg!(
        Id,
        (Id, Id),
        msg!(Id, (), class(c"NSMutableAttributedString"), c"alloc"),
        c"initWithString:attributes:",
        ns_text,
        attrs
    );
    msg!((), (), ns_text, c"release");
    attributed
}

unsafe fn make_attributes(font: Id, color: Id) -> Id {
    let attrs = msg!(
        Id,
        (),
        msg!(Id, (), class(c"NSMutableDictionary"), c"alloc"),
        c"init"
    );
    msg!(
        (),
        (Id, Id),
        attrs,
        c"setObject:forKey:",
        font,
        objc::NSFontAttributeName
    );
    msg!(
        (),
        (Id, Id),
        attrs,
        c"setObject:forKey:",
        color,
        objc::NSForegroundColorAttributeName
    );
    attrs
}

unsafe fn build_layout(text: &str, attrs: Id) -> LineLayout {
    let chars: Vec<char> = text.chars().collect();
    let mut prefix = Vec::with_capacity(chars.len() + 1);
    prefix.push(0.0);
    let mut byte_end = 0;
    for ch in &chars {
        byte_end += ch.len_utf8();
        let previous = prefix[prefix.len() - 1];
        prefix.push(measure_text(&text[..byte_end], attrs).max(previous));
    }
    LineLayout {
        text: text.to_owned(),
        chars,
        prefix,
    }
}

unsafe fn measure_text(text: &str, attrs: Id) -> f64 {
    let string = objc::nsstring(text);
    let size: objc::CGSize = msg!(objc::CGSize, (Id), string, c"sizeWithAttributes:", attrs);
    msg!((), (), string, c"release");
    if size.width.is_finite() && size.width > 0.0 {
        size.width
    } else {
        0.0
    }
}

/// Char range `[start, end)` of a line to show in the menu bar so the sweep
/// head sits near the focus point. `prefix` has one more entry than chars.
fn visible_range(prefix: &[f64], sweep_char: f64, max_width: f64) -> (usize, usize) {
    let count = prefix.len().saturating_sub(1);
    if count == 0 {
        return (0, 0);
    }
    let total = prefix[count];
    if total <= max_width {
        return (0, count);
    }
    let head_x = width_at(prefix, sweep_char);
    let start_x = (head_x - HORIZONTAL_FOCUS * max_width).clamp(0.0, total - max_width);
    let start = index_at_or_after(prefix, start_x);
    let end = index_at_or_before(prefix, start_x + max_width)
        .max(start + 1)
        .min(count);
    (start, end)
}

fn width_at(prefix: &[f64], position: f64) -> f64 {
    let last = prefix.len().saturating_sub(1);
    if last == 0 {
        return 0.0;
    }
    let clamped = position.clamp(0.0, last as f64);
    let index = clamped.floor() as usize;
    if index >= last {
        return prefix[last];
    }
    let fraction = clamped - index as f64;
    prefix[index] + (prefix[index + 1] - prefix[index]) * fraction
}

/// Smallest `i` with `prefix[i] >= x`, clamped to the char count.
fn index_at_or_after(prefix: &[f64], x: f64) -> usize {
    let count = prefix.len().saturating_sub(1);
    for (i, &width) in prefix.iter().enumerate() {
        if width >= x {
            return i.min(count);
        }
    }
    count
}

/// Largest `i` with `prefix[i] <= x`.
fn index_at_or_before(prefix: &[f64], x: f64) -> usize {
    let mut index = 0;
    for (i, &width) in prefix.iter().enumerate() {
        if width <= x {
            index = i;
        } else {
            break;
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::visible_range;

    /// Monospace-ish widths: every char is `width` points wide.
    fn prefix(count: usize, width: f64) -> Vec<f64> {
        (0..=count).map(|i| i as f64 * width).collect()
    }

    #[test]
    fn short_lines_show_in_full() {
        let line = prefix(10, 10.0);
        assert_eq!(visible_range(&line, 0.0, 220.0), (0, 10));
        assert_eq!(visible_range(&line, 4.5, 220.0), (0, 10));
        assert_eq!(visible_range(&line, 10.0, 220.0), (0, 10));
        assert_eq!(visible_range(&[0.0], 0.0, 220.0), (0, 0));
    }

    #[test]
    fn long_lines_scroll_with_the_sweep_head_near_the_focus_point() {
        // 60 chars at 10pt each: 600pt total, 22 chars fit in 220pt.
        let line = prefix(60, 10.0);

        // Start of the line: window stays pinned at the left.
        assert_eq!(visible_range(&line, 0.0, 220.0), (0, 22));
        assert_eq!(visible_range(&line, 10.0, 220.0), (0, 22));

        // Middle: head at 300pt, start_x = 300 - 0.62 * 220 = 163.6pt.
        assert_eq!(visible_range(&line, 30.0, 220.0), (17, 38));

        // End of the line: window pins to the right edge.
        assert_eq!(visible_range(&line, 60.0, 220.0), (38, 60));
        assert_eq!(visible_range(&line, 100.0, 220.0), (38, 60));
    }

    #[test]
    fn visible_window_never_exceeds_the_max_width() {
        let line = prefix(80, 7.5);
        for sweep in 0..=80 {
            let (start, end) = visible_range(&line, sweep as f64, 200.0);
            assert!(start <= end);
            assert!(line[end] - line[start] <= 200.0 + 1e-9);
        }
    }

    #[test]
    fn empty_line_stays_empty() {
        assert_eq!(visible_range(&[0.0], 3.0, 220.0), (0, 0));
    }
}

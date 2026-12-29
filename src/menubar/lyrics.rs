//! Lyric line rendered into the menu bar status item button.
//!
//! Used when lyrics are shown in the menu bar: either asked for with
//! `--display`, or because the Mac has no Touch Bar. The status button keeps
//! its menu; its content switches between an attributed title (the `♪` icon or
//! status text) and a rendered image of the current line with the sung part in
//! the bright label color. Drawing pixels instead of per-character colors lets
//! the sweep and the scroll move smoothly, redrawn at up to ~30 fps.

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::lyrics::{sweep_position, ActiveContent, LyricsStatus};
use crate::now_playing::{PlaybackTiming, Track};
use crate::objc::{self, c_bool, class, msg, Id};
use crate::sync::lock_or_recover;

const FONT_SIZE: f64 = 13.0;
/// Widest the lyric line may get before it scrolls.
const MAX_WIDTH: f64 = 220.0;
/// Fraction of the window left of the sweep head while a long line scrolls.
const HORIZONTAL_FOCUS: f64 = 0.62;
/// Room above and below the glyphs so antialiasing is not clipped.
const VERTICAL_PADDING: f64 = 1.0;
/// Minimum gap between redraws while the sweep is moving. Updating the status
/// item is the expensive part, so the menu bar runs at ~30 fps.
const REDRAW_INTERVAL: Duration = Duration::from_millis(33);
/// RGBA8888 premultiplied: kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big.
const BITMAP_INFO: u32 = 16385;

const SYMBOL: &str = "♪";
const STATUS_LOADING: &str = "Finding lyrics…";
const STATUS_UNAVAILABLE: &str = "No synced lyrics";
const STATUS_FAILED: &str = "Could not load lyrics";
const STATUS_INSTRUMENTAL: &str = "Instrumental";

type CGContextRef = *mut c_void;
type CGColorSpaceRef = *mut c_void;
type CGImageRef = *mut c_void;

extern "C" {
    static NSAppearanceNameAqua: Id;
    static NSAppearanceNameDarkAqua: Id;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
    ) -> CGContextRef;
    fn CGBitmapContextCreateImage(context: CGContextRef) -> CGImageRef;
    fn CGContextRelease(context: CGContextRef);
    fn CGContextScaleCTM(context: CGContextRef, sx: f64, sy: f64);
    fn CGContextClipToRect(context: CGContextRef, rect: objc::CGRect);
    fn CGContextClearRect(context: CGContextRef, rect: objc::CGRect);
    fn CGContextDrawImage(context: CGContextRef, rect: objc::CGRect, image: CGImageRef);
    fn CGContextSaveGState(context: CGContextRef);
    fn CGContextRestoreGState(context: CGContextRef);
    fn CGImageRelease(image: CGImageRef);
    fn CGImageCreateWithImageInRect(image: CGImageRef, rect: objc::CGRect) -> CGImageRef;
}

struct TimeAnchor {
    timing: PlaybackTiming,
    captured_at: Instant,
}

/// Measured widths for one line, keyed by its text.
struct LineLayout {
    text: String,
    /// Width of the first `i` chars.
    prefix: Vec<f64>,
}

/// Rasterized full-line text, cached for the current appearance and line so
/// frames only have to blit clipped slices instead of re-rasterizing glyphs.
struct LineDraw {
    text: String,
    width: f64,
    scale: f64,
    dim_image: CGImageRef,
    bright_image: CGImageRef,
}

#[derive(PartialEq)]
enum Shown {
    Symbol,
    Status(&'static str),
    /// Geometry is stored in tenths of a point so tiny float noise does not
    /// redraw a paused line.
    Line {
        text: String,
        width: i64,
        scroll: i64,
        bright: i64,
    },
}

struct MenubarLyrics {
    button: Id,
    font: Id,
    attrs_bright: Id,
    attrs_dim: Id,
    /// Whether the colors were built for the dark menu bar.
    dark: bool,
    line_height: f64,
    text_y: f64,
    anchor: Option<TimeAnchor>,
    status: LyricsStatus,
    has_track: bool,
    enabled: bool,
    presented: bool,
    layout: Option<LineLayout>,
    line_draw: Option<LineDraw>,
    /// Reusable max-width bitmap for composing the visible slice each frame.
    window_ctx: CGContextRef,
    window_scale: f64,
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
    let ui = {
        let font = msg!(Id, (f64), class(c"NSFont"), c"systemFontOfSize:", FONT_SIZE);
        let ascender: f64 = msg!(f64, (), font, c"ascender");
        let descender: f64 = msg!(f64, (), font, c"descender");
        MenubarLyrics {
            button,
            font,
            attrs_bright: ptr::null_mut(),
            attrs_dim: ptr::null_mut(),
            dark: false,
            line_height: (ascender - descender).ceil() + VERTICAL_PADDING * 2.0,
            text_y: VERTICAL_PADDING,
            anchor: None,
            status: LyricsStatus::Idle,
            has_track: false,
            enabled: false,
            presented: true,
            layout: None,
            line_draw: None,
            window_ctx: ptr::null_mut(),
            window_scale: 0.0,
            shown: None,
            last_draw: None,
        }
    };
    let mut guard = lock_or_recover(&STATE);
    *guard = Some(ui);
    if let Some(ui) = guard.as_mut() {
        let now = Instant::now();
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

/// Advances the sweep while playback is running.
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
    let pool = msg!(
        Id,
        (),
        msg!(Id, (), class(c"NSAutoreleasePool"), c"alloc"),
        c"init"
    );
    draw_inner(ui, now);
    if !pool.is_null() {
        msg!((), (), pool, c"drain");
    }
}

unsafe fn draw_inner(ui: &mut MenubarLyrics, now: Instant) {
    refresh_appearance(ui);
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

struct LineGeometry {
    visible_width: f64,
    scroll_x: f64,
    bright_x: f64,
}

fn tenths(value: f64) -> i64 {
    (value * 10.0).round() as i64
}

unsafe fn draw_line(ui: &mut MenubarLyrics, text: &str, sweep: f64) {
    if ui.layout.as_ref().is_none_or(|layout| layout.text != text) {
        ui.layout = Some(build_layout(text, ui.attrs_bright));
    }
    let Some((geometry, total_width)) = ui.layout.as_ref().map(|layout| {
        (
            window_geometry(&layout.prefix, sweep, MAX_WIDTH),
            layout.prefix.last().copied().unwrap_or(0.0),
        )
    }) else {
        return;
    };
    ensure_line_draw(ui, text, total_width);
    if geometry.visible_width <= 0.0 {
        show_symbol(ui);
        return;
    }
    let key = Shown::Line {
        text: text.to_owned(),
        width: tenths(geometry.visible_width),
        scroll: tenths(geometry.scroll_x),
        bright: tenths(geometry.bright_x),
    };
    if ui.shown.as_ref() == Some(&key) {
        return;
    }
    if render_line_image(ui, &geometry) {
        ui.shown = Some(key);
    }
}

/// Rebuilds the color-carrying attribute dictionaries when the menu bar
/// switches between light and dark appearance.
unsafe fn refresh_appearance(ui: &mut MenubarLyrics) {
    let dark = appearance_is_dark(ui.button);
    if !ui.attrs_bright.is_null() && ui.dark == dark {
        return;
    }
    ui.dark = dark;
    let (bright_white, bright_alpha, dim_white, dim_alpha) = if dark {
        (1.0, 1.0, 1.0, 0.5)
    } else {
        (0.0, 0.85, 0.0, 0.5)
    };
    let bright = msg!(
        Id,
        (f64, f64),
        class(c"NSColor"),
        c"colorWithWhite:alpha:",
        bright_white,
        bright_alpha
    );
    let dim = msg!(
        Id,
        (f64, f64),
        class(c"NSColor"),
        c"colorWithWhite:alpha:",
        dim_white,
        dim_alpha
    );
    release_object(ui.attrs_bright);
    release_object(ui.attrs_dim);
    ui.attrs_bright = make_attributes(ui.font, bright);
    ui.attrs_dim = make_attributes(ui.font, dim);
    if let Some(line) = ui.line_draw.take() {
        release_line(line);
    }
    ui.shown = None;
}

/// Whether the status button's effective appearance is a dark one.
fn appearance_is_dark(button: Id) -> bool {
    let appearance: Id = msg!(Id, (), button, c"effectiveAppearance");
    if appearance.is_null() {
        return false;
    }
    let candidates = msg!(
        Id,
        (),
        msg!(Id, (), class(c"NSMutableArray"), c"alloc"),
        c"init"
    );
    if candidates.is_null() {
        return false;
    }
    let (aqua, dark_aqua) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    msg!((), (Id), candidates, c"addObject:", aqua);
    msg!((), (Id), candidates, c"addObject:", dark_aqua);
    let best: Id = msg!(
        Id,
        (Id),
        appearance,
        c"bestMatchFromAppearancesWithNames:",
        candidates
    );
    let dark = !best.is_null()
        && objc::bool_from_c(msg!(objc::Bool, (Id), best, c"isEqualToString:", dark_aqua));
    msg!((), (), candidates, c"release");
    dark
}

unsafe fn release_line(line: LineDraw) {
    release_image(line.dim_image);
    release_image(line.bright_image);
}

unsafe fn release_image(image: CGImageRef) {
    if !image.is_null() {
        CGImageRelease(image);
    }
}

unsafe fn ensure_line_draw(ui: &mut MenubarLyrics, text: &str, width: f64) {
    let scale = backing_scale(ui.button);
    if ui
        .line_draw
        .as_ref()
        .is_some_and(|line| line.text == text && line.scale == scale)
    {
        return;
    }
    if let Some(old) = ui.line_draw.take() {
        release_line(old);
    }
    let dim = attributed_string(text, ui.attrs_dim);
    let bright = attributed_string(text, ui.attrs_bright);
    let dim_image = render_text_image(dim, width, ui.line_height, ui.text_y, scale);
    let bright_image = render_text_image(bright, width, ui.line_height, ui.text_y, scale);
    release_object(dim);
    release_object(bright);
    ui.line_draw = Some(LineDraw {
        text: text.to_owned(),
        width,
        scale,
        dim_image,
        bright_image,
    });
}

/// Rasterizes one attributed line into a full-width bitmap at `scale`.
unsafe fn render_text_image(
    text: Id,
    width: f64,
    height: f64,
    text_y: f64,
    scale: f64,
) -> CGImageRef {
    let pixel_width = (width * scale).ceil().max(1.0) as usize;
    let pixel_height = (height * scale).ceil().max(1.0) as usize;
    let space = CGColorSpaceCreateDeviceRGB();
    if space.is_null() {
        return ptr::null_mut();
    }
    let cg = CGBitmapContextCreate(
        ptr::null_mut(),
        pixel_width,
        pixel_height,
        8,
        pixel_width * 4,
        space,
        BITMAP_INFO,
    );
    CGColorSpaceRelease(space);
    if cg.is_null() {
        return ptr::null_mut();
    }
    CGContextScaleCTM(cg, scale, scale);

    let context = msg!(
        Id,
        (Id, objc::Bool),
        class(c"NSGraphicsContext"),
        c"graphicsContextWithCGContext:flipped:",
        cg as Id,
        c_bool(false)
    );
    if context.is_null() {
        CGContextRelease(cg);
        return ptr::null_mut();
    }
    let previous: Id = msg!(Id, (), class(c"NSGraphicsContext"), c"currentContext");
    msg!(
        (),
        (Id),
        class(c"NSGraphicsContext"),
        c"setCurrentContext:",
        context
    );
    msg!(
        (),
        (objc::CGPoint),
        text,
        c"drawAtPoint:",
        objc::CGPoint { x: 0.0, y: text_y }
    );
    msg!(
        (),
        (Id),
        class(c"NSGraphicsContext"),
        c"setCurrentContext:",
        previous
    );

    let image = CGBitmapContextCreateImage(cg);
    CGContextRelease(cg);
    image
}

/// Composes the visible slice from the cached line bitmaps and sets it on the
/// status button.
unsafe fn render_line_image(ui: &mut MenubarLyrics, geometry: &LineGeometry) -> bool {
    let scale = backing_scale(ui.button);
    let cg = ensure_window_context(ui, scale);
    if cg.is_null() {
        return false;
    }
    let Some(line) = ui.line_draw.as_ref() else {
        return false;
    };
    if line.dim_image.is_null() || line.bright_image.is_null() {
        return false;
    }
    let height = ui.line_height;

    CGContextClearRect(cg, objc::rect(0.0, 0.0, MAX_WIDTH, height));
    let full_rect = objc::rect(-geometry.scroll_x, 0.0, line.width, height);

    CGContextSaveGState(cg);
    CGContextClipToRect(cg, objc::rect(0.0, 0.0, geometry.visible_width, height));
    CGContextDrawImage(cg, full_rect, line.dim_image);
    CGContextRestoreGState(cg);

    if geometry.bright_x > 0.0 {
        CGContextSaveGState(cg);
        CGContextClipToRect(cg, objc::rect(0.0, 0.0, geometry.bright_x, height));
        CGContextDrawImage(cg, full_rect, line.bright_image);
        CGContextRestoreGState(cg);
    }

    let full = CGBitmapContextCreateImage(cg);
    if full.is_null() {
        return false;
    }
    let pixel_width = (geometry.visible_width * scale).ceil().max(1.0);
    let pixel_height = (height * scale).ceil().max(1.0);
    let slice = CGImageCreateWithImageInRect(full, objc::rect(0.0, 0.0, pixel_width, pixel_height));
    CGImageRelease(full);
    if slice.is_null() {
        return false;
    }
    let image = msg!(
        Id,
        (Id, objc::CGSize),
        msg!(Id, (), class(c"NSImage"), c"alloc"),
        c"initWithCGImage:size:",
        slice as Id,
        objc::CGSize {
            width: geometry.visible_width,
            height,
        }
    );
    CGImageRelease(slice);
    if image.is_null() {
        return false;
    }
    let empty = attributed_string("", ui.attrs_dim);
    msg!((), (Id), ui.button, c"setAttributedTitle:", empty);
    release_object(empty);
    msg!((), (Id), ui.button, c"setImage:", image);
    release_object(image);
    true
}

/// The reusable max-width window bitmap, recreated if the backing scale changes.
unsafe fn ensure_window_context(ui: &mut MenubarLyrics, scale: f64) -> CGContextRef {
    if !ui.window_ctx.is_null() && ui.window_scale == scale {
        return ui.window_ctx;
    }
    if !ui.window_ctx.is_null() {
        CGContextRelease(ui.window_ctx);
        ui.window_ctx = ptr::null_mut();
    }
    let pixel_width = (MAX_WIDTH * scale).ceil().max(1.0) as usize;
    let pixel_height = (ui.line_height * scale).ceil().max(1.0) as usize;
    let space = CGColorSpaceCreateDeviceRGB();
    if space.is_null() {
        return ptr::null_mut();
    }
    let cg = CGBitmapContextCreate(
        ptr::null_mut(),
        pixel_width,
        pixel_height,
        8,
        pixel_width * 4,
        space,
        BITMAP_INFO,
    );
    CGColorSpaceRelease(space);
    if cg.is_null() {
        return ptr::null_mut();
    }
    CGContextScaleCTM(cg, scale, scale);
    ui.window_ctx = cg;
    ui.window_scale = scale;
    cg
}

fn backing_scale(button: Id) -> f64 {
    let window: Id = msg!(Id, (), button, c"window");
    let screen = if window.is_null() {
        ptr::null_mut()
    } else {
        msg!(Id, (), window, c"screen")
    };
    let screen = if screen.is_null() {
        msg!(Id, (), class(c"NSScreen"), c"mainScreen")
    } else {
        screen
    };
    if screen.is_null() {
        return 1.0;
    }
    let scale: f64 = msg!(f64, (), screen, c"backingScaleFactor");
    if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    }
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

/// Sets an attributed title with `bright` in the label color and `dim` in the
/// secondary label color, clearing any lyric image first.
unsafe fn set_title(button: Id, bright_attrs: Id, bright: &str, dim_attrs: Id, dim: &str) {
    msg!((), (Id), button, c"setImage:", ptr::null_mut());
    let title = if bright.is_empty() {
        attributed_string(dim, dim_attrs)
    } else {
        let head = attributed_string(bright, bright_attrs);
        if !dim.is_empty() {
            let tail = attributed_string(dim, dim_attrs);
            msg!((), (Id), head, c"appendAttributedString:", tail);
            release_object(tail);
        }
        head
    };
    msg!((), (Id), button, c"setAttributedTitle:", title);
    release_object(title);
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
    release_object(ns_text);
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

unsafe fn release_object(object: Id) {
    if !object.is_null() {
        msg!((), (), object, c"release");
    }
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
        prefix,
    }
}

unsafe fn measure_text(text: &str, attrs: Id) -> f64 {
    let string = objc::nsstring(text);
    let size: objc::CGSize = msg!(objc::CGSize, (Id), string, c"sizeWithAttributes:", attrs);
    release_object(string);
    if size.width.is_finite() && size.width > 0.0 {
        size.width
    } else {
        0.0
    }
}

/// Window geometry for a line at `sweep_char`: how much of the line is visible
/// (capped at `max_width`), how far it has scrolled left, and where the sweep
/// head lands inside the window.
fn window_geometry(prefix: &[f64], sweep_char: f64, max_width: f64) -> LineGeometry {
    let count = prefix.len().saturating_sub(1);
    if count == 0 || max_width <= 0.0 {
        return LineGeometry {
            visible_width: 0.0,
            scroll_x: 0.0,
            bright_x: 0.0,
        };
    }
    let total = prefix[count];
    let head_x = width_at(prefix, sweep_char);
    let visible_width = total.min(max_width);
    let scroll_x = (head_x - HORIZONTAL_FOCUS * max_width).clamp(0.0, (total - max_width).max(0.0));
    let bright_x = (head_x - scroll_x).clamp(0.0, visible_width);
    LineGeometry {
        visible_width,
        scroll_x,
        bright_x,
    }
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

#[cfg(test)]
mod tests {
    use super::window_geometry;

    /// Monospace-ish widths: every char is `width` points wide.
    fn prefix(count: usize, width: f64) -> Vec<f64> {
        (0..=count).map(|i| i as f64 * width).collect()
    }

    #[test]
    fn short_lines_show_in_full_without_scrolling() {
        let line = prefix(10, 10.0);
        let start = window_geometry(&line, 0.0, 220.0);
        assert_eq!(start.visible_width, 100.0);
        assert_eq!(start.scroll_x, 0.0);
        assert_eq!(start.bright_x, 0.0);

        let middle = window_geometry(&line, 4.5, 220.0);
        assert_eq!(middle.visible_width, 100.0);
        assert_eq!(middle.scroll_x, 0.0);
        assert!((middle.bright_x - 45.0).abs() < 1e-9);

        let end = window_geometry(&line, 10.0, 220.0);
        assert_eq!(end.bright_x, 100.0);
    }

    #[test]
    fn long_lines_scroll_with_the_sweep_head_near_the_focus_point() {
        // 60 chars at 10pt each: 600pt total, 220pt window.
        let line = prefix(60, 10.0);

        // Start of the line: window pinned at the left.
        let start = window_geometry(&line, 0.0, 220.0);
        assert_eq!(start.visible_width, 220.0);
        assert_eq!(start.scroll_x, 0.0);
        assert_eq!(start.bright_x, 0.0);
        let early = window_geometry(&line, 10.0, 220.0);
        assert_eq!(early.scroll_x, 0.0);
        assert_eq!(early.bright_x, 100.0);

        // Middle: head at 300pt, scroll = 300 - 0.62 * 220 = 163.6pt.
        let middle = window_geometry(&line, 30.0, 220.0);
        assert!((middle.scroll_x - 163.6).abs() < 1e-9);
        assert!((middle.bright_x - 136.4).abs() < 1e-9);

        // End of the line: window pinned to the right edge.
        let end = window_geometry(&line, 60.0, 220.0);
        assert!((end.scroll_x - 380.0).abs() < 1e-9);
        assert_eq!(end.bright_x, 220.0);
        let past = window_geometry(&line, 100.0, 220.0);
        assert_eq!(past.scroll_x, 380.0);
        assert_eq!(past.bright_x, 220.0);
    }

    #[test]
    fn window_stays_within_bounds_at_every_sweep_position() {
        let line = prefix(80, 7.5);
        for sweep in 0..=80 {
            let geometry = window_geometry(&line, sweep as f64, 200.0);
            assert!(geometry.visible_width <= 200.0);
            assert!(geometry.scroll_x >= 0.0);
            assert!(geometry.scroll_x + geometry.visible_width <= line[80] + 1e-9);
            assert!(geometry.bright_x >= 0.0);
            assert!(geometry.bright_x <= geometry.visible_width);
        }
    }

    #[test]
    fn empty_line_has_no_geometry() {
        let empty = window_geometry(&[0.0], 3.0, 220.0);
        assert_eq!(empty.visible_width, 0.0);
        assert_eq!(empty.scroll_x, 0.0);
        assert_eq!(empty.bright_x, 0.0);
    }
}

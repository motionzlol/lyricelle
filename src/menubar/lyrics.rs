//! draws the current lyric line into the menu bar status item.
//!
//! used when lyrics go in the menu bar (--display or no touch bar). button
//! keeps its menu. ♪ / status text are an attributed title; the lyric line is
//! an image so sweep + scroll move smooth instead of stepping per char.
//! redraws capped around 48fps.

use std::ffi::c_void;
use std::ptr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::lyrics::{sweep_position, ActiveContent, LyricsStatus};
use crate::now_playing::{PlaybackTiming, Track};
use crate::objc::{self, c_bool, class, msg, Id};
use crate::sync::lock_or_recover;

const FONT_SIZE: f64 = 13.0;
// line scrolls past this width
const MAX_WIDTH: f64 = 220.0;
// where the sweep head sits while scrolling
const HORIZONTAL_FOCUS: f64 = 0.62;
// width of the soft edge fade on scrolled lines
const SCROLL_FADE: f64 = 14.0;
// soft edge where the bright sweep fill meets the dim text
const SWEEP_FEATHER: f64 = 8.0;
// kCGBlendModeDestinationIn
const BLEND_DESTINATION_IN: i32 = 22;
// a bit of room top/bottom so glyph edges don't clip
const VERTICAL_PADDING: f64 = 1.0;
// status item updates are pricey, cap redraws at 48fps
const REDRAW_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 48);
// new line slides up and fades in over this long
const LINE_ANIMATE: Duration = Duration::from_millis(180);
const LINE_RISE: f64 = 5.0;
// rgba8888 premultiplied: kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
const BITMAP_INFO: u32 = 16385;

const SYMBOL: &str = "♪";
const STATUS_LOADING: &str = "Finding lyrics…";
const STATUS_UNAVAILABLE: &str = "No synced lyrics";
const STATUS_FAILED: &str = "Could not load lyrics";
const STATUS_INSTRUMENTAL: &str = "Instrumental";

type CGContextRef = *mut c_void;
type CGColorSpaceRef = *mut c_void;
type CGImageRef = *mut c_void;
type CGGradientRef = *mut c_void;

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
    fn CGContextSetAlpha(context: CGContextRef, alpha: f64);
    fn CGContextSetBlendMode(context: CGContextRef, mode: i32);
    fn CGContextBeginTransparencyLayer(context: CGContextRef, auxiliary_info: *mut c_void);
    fn CGContextEndTransparencyLayer(context: CGContextRef);
    fn CGContextDrawLinearGradient(
        context: CGContextRef,
        gradient: CGGradientRef,
        start: objc::CGPoint,
        end: objc::CGPoint,
        options: u32,
    );
    fn CGGradientCreateWithColorComponents(
        space: CGColorSpaceRef,
        components: *const f64,
        locations: *const f64,
        count: usize,
    ) -> CGGradientRef;
    fn CGGradientRelease(gradient: CGGradientRef);
    fn CGImageRelease(image: CGImageRef);
    fn CGImageCreateWithImageInRect(image: CGImageRef, rect: objc::CGRect) -> CGImageRef;
}

struct TimeAnchor {
    timing: PlaybackTiming,
    captured_at: Instant,
}

// measured char widths for one line
struct LineLayout {
    text: String,
    // width of the first i chars
    prefix: Vec<f64>,
}

// full-line text pre-rendered to bitmaps; frames just blit clipped slices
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
    // tenths of a point, so float noise doesn't redraw a paused line
    Line {
        text: String,
        width: i64,
        scroll: i64,
        bright: i64,
        enter: i64,
    },
}

struct MenubarLyrics {
    button: Id,
    font: Id,
    attrs_bright: Id,
    attrs_dim: Id,
    // colors were built for the dark menu bar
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
    // reused max-width bitmap for building the visible slice
    window_ctx: CGContextRef,
    window_scale: f64,
    shown: Option<Shown>,
    next_draw: Option<Instant>,
    last_line: Option<usize>,
    line_started: Option<Instant>,
}

// appkit pointers are main-thread only, kept under STATE
unsafe impl Send for MenubarLyrics {}

static STATE: Mutex<Option<MenubarLyrics>> = Mutex::new(None);

// take over the status item button as the lyric display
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
            next_draw: None,
            last_line: None,
            line_started: None,
        }
    };
    let mut guard = lock_or_recover(&STATE);
    *guard = Some(ui);
    if let Some(ui) = guard.as_mut() {
        let now = Instant::now();
        unsafe { draw(ui, now) };
    }
}

// turn menu bar lyrics on/off
pub(crate) fn set_enabled(enabled: bool) {
    redraw_now(|ui, now| {
        ui.enabled = enabled;
        unsafe { draw(ui, now) };
    });
}

// expanded vs collapsed back to ♪
pub(crate) fn set_presented(presented: bool) {
    redraw_now(|ui, now| {
        ui.presented = presented;
        unsafe { draw(ui, now) };
    });
}

// empty track -> ♪
pub(crate) fn set_now_playing(track: &Track) {
    redraw_now(|ui, now| {
        ui.has_track = !track.title.is_empty();
        if !ui.has_track {
            ui.anchor = None;
        }
        unsafe { draw(ui, now) };
    });
}

// new timing anchor. observed_at = when reader got the frame, transit = how long it took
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

// loading / ready / instrumental / failed...
pub(crate) fn set_lyrics_status(status: LyricsStatus) {
    redraw_now(|ui, now| {
        ui.status = status;
        ui.shown = None;
        ui.last_line = None;
        ui.line_started = None;
        unsafe { draw(ui, now) };
    });
}

// tick while playing
pub(crate) fn refresh() {
    let mut guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let now = Instant::now();
    let Some(next_draw) = schedule_frame(ui.next_draw, now, REDRAW_INTERVAL) else {
        return;
    };
    ui.next_draw = Some(next_draw);
    unsafe { draw(ui, now) };
}

// the 60fps lyric timer ticks faster than 48fps; nudge the deadline so the
// average cadence lands on 48 without dropping to every other tick
fn schedule_frame(next_due: Option<Instant>, now: Instant, interval: Duration) -> Option<Instant> {
    let Some(due) = next_due else {
        return Some(now + interval);
    };
    if now < due {
        return None;
    }
    let next = if now.saturating_duration_since(due) >= interval {
        now + interval
    } else {
        due + interval
    };
    Some(next)
}

fn is_playing(ui: &MenubarLyrics) -> bool {
    ui.anchor
        .as_ref()
        .is_some_and(|anchor| anchor.timing.rate.is_finite() && anchor.timing.rate > 0.0)
}

// any work for the lyric timer?
pub(crate) fn needs_animation() -> bool {
    let guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_ref() else {
        return false;
    };
    if !ui.enabled || !ui.presented || !ui.has_track {
        return false;
    }
    // keep ticking until the final animation frame clears line_started
    let animating = ui.line_started.is_some();
    (is_playing(ui) || animating) && matches!(&ui.status, LyricsStatus::Ready(_))
}

fn redraw_now(draw_ui: impl FnOnce(&mut MenubarLyrics, Instant)) {
    let mut guard = lock_or_recover(&STATE);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let now = Instant::now();
    ui.next_draw = Some(now + REDRAW_INTERVAL);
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
    let (text, sweep, index) = match &ui.status {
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
            (line.text.clone(), sweep_position(line, elapsed), index)
        }
    };
    if ui.last_line != Some(index) {
        ui.last_line = Some(index);
        // paused/seeking lines just appear; no slow timer start or blank flash
        ui.line_started = is_playing(ui).then_some(now);
    }
    draw_line(ui, &text, sweep, now);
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

unsafe fn draw_line(ui: &mut MenubarLyrics, text: &str, sweep: f64, now: Instant) {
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
    let (enter, rise, enter_key) = line_animation(ui.line_started, now);
    if ui
        .line_started
        .is_some_and(|started| now.saturating_duration_since(started) >= LINE_ANIMATE)
    {
        ui.line_started = None;
    }
    let key = Shown::Line {
        text: text.to_owned(),
        width: tenths(geometry.visible_width),
        scroll: tenths(geometry.scroll_x),
        bright: tenths(geometry.bright_x),
        enter: enter_key,
    };
    if ui.shown.as_ref() == Some(&key) {
        return;
    }
    if render_line_image(ui, &geometry, enter, rise) {
        ui.shown = Some(key);
    }
}

fn line_animation(started: Option<Instant>, now: Instant) -> (f64, f64, i64) {
    let Some(started) = started else {
        return (1.0, 0.0, 1000);
    };
    let raw = (now.saturating_duration_since(started).as_secs_f64() / LINE_ANIMATE.as_secs_f64())
        .clamp(0.0, 1.0);
    let enter = 1.0 - (1.0 - raw).powi(3);
    let rise = -LINE_RISE * (1.0 - enter);
    (enter, rise, (enter * 1000.0).round() as i64)
}

// rebuild colors when menubar flips light/dark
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

// is the status button in dark appearance?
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
    // rebuilt bitmaps -> make sure the next draw blits them even if
    // geometry didn't change (paused line, moving between displays)
    ui.shown = None;
}

// draw one attributed line into a bitmap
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

// blit the visible slice onto the button and return whether it worked
unsafe fn render_line_image(
    ui: &mut MenubarLyrics,
    geometry: &LineGeometry,
    enter: f64,
    rise: f64,
) -> bool {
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
    let full_rect = objc::rect(-geometry.scroll_x, rise, line.width, height);

    CGContextSaveGState(cg);
    CGContextSetAlpha(cg, enter);
    CGContextSaveGState(cg);
    CGContextClipToRect(cg, objc::rect(0.0, 0.0, geometry.visible_width, height));
    CGContextDrawImage(cg, full_rect, line.dim_image);
    CGContextRestoreGState(cg);

    if geometry.bright_x > 0.0 {
        CGContextSaveGState(cg);
        CGContextClipToRect(cg, objc::rect(0.0, 0.0, geometry.bright_x, height));
        draw_sweep_fill(cg, geometry, line.bright_image, full_rect, height);
        CGContextRestoreGState(cg);
    }
    CGContextRestoreGState(cg);

    apply_scroll_fade(cg, geometry, line.width, height);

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

// (feather start, feather end) x range at the front of the bright fill
fn sweep_feather(geometry: &LineGeometry) -> Option<(f64, f64)> {
    if geometry.bright_x <= 0.0 || geometry.bright_x >= geometry.visible_width {
        return None;
    }
    let start = (geometry.bright_x - SWEEP_FEATHER).max(0.0);
    (geometry.bright_x - start > 0.5).then_some((start, geometry.bright_x))
}

// draw the bright sweep slice, fading its leading edge into the dim text
unsafe fn draw_sweep_fill(
    cg: CGContextRef,
    geometry: &LineGeometry,
    image: CGImageRef,
    rect: objc::CGRect,
    height: f64,
) {
    let Some((start, end)) = sweep_feather(geometry) else {
        CGContextDrawImage(cg, rect, image);
        return;
    };
    let space = CGColorSpaceCreateDeviceRGB();
    if space.is_null() {
        CGContextDrawImage(cg, rect, image);
        return;
    }
    let colors = [1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0];
    let locations = [0.0, 1.0];
    let gradient =
        CGGradientCreateWithColorComponents(space, colors.as_ptr(), locations.as_ptr(), 2);
    if gradient.is_null() {
        CGColorSpaceRelease(space);
        CGContextDrawImage(cg, rect, image);
        return;
    }
    // separate layer so destinationIn only masks the bright slice, not the dim text under it
    CGContextBeginTransparencyLayer(cg, ptr::null_mut());
    CGContextDrawImage(cg, rect, image);
    CGContextClipToRect(cg, objc::rect(start, 0.0, end - start, height));
    CGContextSetBlendMode(cg, BLEND_DESTINATION_IN);
    CGContextDrawLinearGradient(
        cg,
        gradient,
        objc::CGPoint { x: start, y: 0.0 },
        objc::CGPoint { x: end, y: 0.0 },
        0,
    );
    CGContextEndTransparencyLayer(cg);
    CGGradientRelease(gradient);
    CGColorSpaceRelease(space);
}

// (fade left, fade right) for a line scrolled inside the visible window
fn scroll_fades(geometry: &LineGeometry, total_width: f64) -> (bool, bool) {
    let left = geometry.scroll_x > 0.5;
    let right = geometry.scroll_x + geometry.visible_width < total_width - 0.5;
    (left, right)
}

// soften whichever edges of a scrolled line are cut off
unsafe fn apply_scroll_fade(
    cg: CGContextRef,
    geometry: &LineGeometry,
    total_width: f64,
    height: f64,
) {
    let (fade_left, fade_right) = scroll_fades(geometry, total_width);
    if (!fade_left && !fade_right) || geometry.visible_width <= 0.0 {
        return;
    }
    let fade = SCROLL_FADE.min(geometry.visible_width / 2.0);
    let space = CGColorSpaceCreateDeviceRGB();
    if space.is_null() {
        return;
    }
    let colors = [1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let locations = [0.0, 1.0];
    let gradient =
        CGGradientCreateWithColorComponents(space, colors.as_ptr(), locations.as_ptr(), 2);
    if !gradient.is_null() {
        if fade_left {
            CGContextSaveGState(cg);
            CGContextClipToRect(cg, objc::rect(0.0, 0.0, fade, height));
            CGContextSetBlendMode(cg, BLEND_DESTINATION_IN);
            CGContextDrawLinearGradient(
                cg,
                gradient,
                objc::CGPoint { x: 0.0, y: 0.0 },
                objc::CGPoint { x: fade, y: 0.0 },
                0,
            );
            CGContextRestoreGState(cg);
        }
        if fade_right {
            let edge = geometry.visible_width;
            CGContextSaveGState(cg);
            CGContextClipToRect(cg, objc::rect(edge - fade, 0.0, fade, height));
            CGContextSetBlendMode(cg, BLEND_DESTINATION_IN);
            CGContextDrawLinearGradient(
                cg,
                gradient,
                objc::CGPoint { x: edge, y: 0.0 },
                objc::CGPoint {
                    x: edge - fade,
                    y: 0.0,
                },
                0,
            );
            CGContextRestoreGState(cg);
        }
        CGGradientRelease(gradient);
    }
    CGColorSpaceRelease(space);
}

// one bitmap reused every frame, redone if scale changes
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
    ui.last_line = None;
    ui.line_started = None;
    if ui.shown.as_ref() == Some(&Shown::Symbol) {
        return;
    }
    set_title(ui.button, ui.attrs_bright, SYMBOL, ui.attrs_dim, "");
    ui.shown = Some(Shown::Symbol);
}

unsafe fn show_status(ui: &mut MenubarLyrics, text: &'static str) {
    ui.last_line = None;
    ui.line_started = None;
    let key = Shown::Status(text);
    if ui.shown.as_ref() == Some(&key) {
        return;
    }
    set_title(ui.button, ui.attrs_bright, "", ui.attrs_dim, text);
    ui.shown = Some(key);
}

// bright text in label colour, dim in secondary; clears any image first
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

// visible width, scroll offset, and sweep head x for a line at sweep_char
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
    use super::{
        line_animation, schedule_frame, scroll_fades, sweep_feather, window_geometry, LineGeometry,
        LINE_ANIMATE, LINE_RISE, REDRAW_INTERVAL, SWEEP_FEATHER,
    };
    use std::time::{Duration, Instant};

    // pretend every char is `width` points wide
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
        // 60 chars * 10pt = 600pt, window is 220pt
        let line = prefix(60, 10.0);

        // head at start: pinned left
        let start = window_geometry(&line, 0.0, 220.0);
        assert_eq!(start.visible_width, 220.0);
        assert_eq!(start.scroll_x, 0.0);
        assert_eq!(start.bright_x, 0.0);
        let early = window_geometry(&line, 10.0, 220.0);
        assert_eq!(early.scroll_x, 0.0);
        assert_eq!(early.bright_x, 100.0);

        // middle: head at 300pt, scroll = 300 - 0.62*220 = 163.6
        let middle = window_geometry(&line, 30.0, 220.0);
        assert!((middle.scroll_x - 163.6).abs() < 1e-9);
        assert!((middle.bright_x - 136.4).abs() < 1e-9);

        // head at end: pinned right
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
    fn scroll_fades_only_cut_off_edges() {
        let line = prefix(60, 10.0);
        let start = window_geometry(&line, 0.0, 220.0);
        assert_eq!(scroll_fades(&start, line[60]), (false, true));
        let early = window_geometry(&line, 10.0, 220.0);
        assert_eq!(scroll_fades(&early, line[60]), (false, true));
        let middle = window_geometry(&line, 30.0, 220.0);
        assert_eq!(scroll_fades(&middle, line[60]), (true, true));
        let end = window_geometry(&line, 60.0, 220.0);
        assert_eq!(scroll_fades(&end, line[60]), (true, false));

        let short = prefix(10, 10.0);
        let fits = window_geometry(&short, 5.0, 220.0);
        assert_eq!(scroll_fades(&fits, short[10]), (false, false));

        let tiny_scroll = LineGeometry {
            visible_width: 220.0,
            scroll_x: 0.4,
            bright_x: 0.0,
        };
        assert_eq!(scroll_fades(&tiny_scroll, 300.0), (false, true));
        let tiny_right = LineGeometry {
            visible_width: 220.0,
            scroll_x: 80.0,
            bright_x: 0.0,
        };
        assert_eq!(scroll_fades(&tiny_right, 300.4), (true, false));
    }

    #[test]
    fn sweep_feather_only_softens_a_mid_line_head() {
        let short = prefix(10, 10.0);

        let start = window_geometry(&short, 0.0, 220.0);
        assert_eq!(sweep_feather(&start), None);

        let mid = window_geometry(&short, 5.0, 220.0);
        assert_eq!(sweep_feather(&mid), Some((50.0 - SWEEP_FEATHER, 50.0)));

        let done = window_geometry(&short, 10.0, 220.0);
        assert_eq!(sweep_feather(&done), None);

        // head closer to the left edge than the feather width
        let early = window_geometry(&short, 0.5, 220.0);
        assert_eq!(sweep_feather(&early), Some((0.0, 5.0)));

        // long line fully scrolled to the end: head at the right edge, no feather
        let long = prefix(60, 10.0);
        let end = window_geometry(&long, 60.0, 220.0);
        assert_eq!(sweep_feather(&end), None);
        let rolling = window_geometry(&long, 30.0, 220.0);
        let (start, end) = sweep_feather(&rolling).unwrap();
        assert!((end - rolling.bright_x).abs() < 1e-9);
        assert!((end - start - SWEEP_FEATHER).abs() < 1e-9);
    }

    #[test]
    fn frames_schedule_at_average_48fps_on_a_60fps_tick() {
        let start = Instant::now();
        let mut next_due = None;
        let mut draws = 0;
        for tick in 0..=60 {
            let now = start + Duration::from_nanos(tick * 1_000_000_000 / 60);
            if let Some(next) = schedule_frame(next_due, now, REDRAW_INTERVAL) {
                next_due = Some(next);
                draws += 1;
            }
        }
        assert!(
            (47..=49).contains(&draws),
            "drew {draws} frames in a second"
        );
    }

    #[test]
    fn new_line_eases_up_and_fades_in() {
        let start = Instant::now();
        assert_eq!(line_animation(None, start), (1.0, 0.0, 1000));

        let (enter, rise, key) = line_animation(Some(start), start);
        assert_eq!(enter, 0.0);
        assert_eq!(rise, -LINE_RISE);
        assert_eq!(key, 0);

        let mid = start + LINE_ANIMATE / 2;
        let (enter, rise, key) = line_animation(Some(start), mid);
        assert!(enter > 0.5 && enter < 1.0);
        assert!(rise < 0.0 && rise > -LINE_RISE);
        assert!(key > 500 && key < 1000);

        let done = start + LINE_ANIMATE;
        let (enter, rise, key) = line_animation(Some(start), done);
        assert_eq!(enter, 1.0);
        assert_eq!(rise, 0.0);
        assert_eq!(key, 1000);
        assert_eq!(
            line_animation(Some(start), done + Duration::from_millis(1)).0,
            1.0
        );
    }

    #[test]
    fn empty_line_has_no_geometry() {
        let empty = window_geometry(&[0.0], 3.0, 220.0);
        assert_eq!(empty.visible_width, 0.0);
        assert_eq!(empty.scroll_x, 0.0);
        assert_eq!(empty.bright_x, 0.0);
    }
}

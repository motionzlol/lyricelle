//! Text-lane measurement, marquee geometry, and per-frame lane drawing.

use crate::objc::{self, msg, Id};
use crate::touchbar::BAR_HEIGHT;

use super::views::{lyric_font, measure_text, set_hidden};
use super::*;

/// Fraction of the region left of the sweep head while a long line scrolls.
const HORIZONTAL_FOCUS: f64 = 0.62;
const END_PADDING: f64 = 8.0;
/// Extra label width for AppKit cell padding; without it the last glyph clips.
const LABEL_EXTRA_WIDTH: f64 = 16.0;
/// Pixels the bright clip leads the sweep head to avoid clipping glyph overhang.
const SWEEP_REVEAL_PAD: f64 = 5.0;
/// Minimum spare width before a line is centered instead of scrolled.
const FIT_MARGIN: f64 = 12.0;
const SCROLL_END_SLACK: f64 = 4.0;

/// Font metrics for one lane (the lead line or its backing vocal).
pub(super) struct LineLayout {
    pub(super) font: Id,
    pub(super) width: f64,
    /// Width of every character prefix (`prefix[0] == 0`).
    pub(super) prefix: Vec<f64>,
}

// AppKit objects are only used on the main thread; the mutex is for Send.
unsafe impl Send for LineLayout {}

struct LaneGeometry {
    text_x: f64,
    clip_width: f64,
}

pub(super) unsafe fn build_layout(text: &str, font_size: f64) -> LineLayout {
    let font = lyric_font(font_size);
    let mut prefix = Vec::with_capacity(text.chars().count() + 1);
    prefix.push(0.0);
    for (index, character) in text.char_indices() {
        let end = index + character.len_utf8();
        prefix.push(measure_text(&text[..end], font).max(0.0));
    }
    let width = prefix.last().copied().unwrap_or(0.0);
    LineLayout {
        font,
        width,
        prefix,
    }
}

fn prefix_pixels(prefix: &[f64], position: f64) -> f64 {
    if prefix.len() <= 1 || position <= 0.0 {
        return 0.0;
    }
    let last = prefix.len() - 1;
    let clamped = position.clamp(0.0, last as f64);
    let index = clamped.floor() as usize;
    let fraction = clamped - index as f64;
    if index >= last {
        return prefix[last];
    }
    prefix[index] + (prefix[index + 1] - prefix[index]) * fraction
}

fn lane_geometry(layout: &LineLayout, sweep: f64, region_width: f64) -> LaneGeometry {
    let width = layout.width;
    let char_count = layout.prefix.len().saturating_sub(1);
    let head_px = if char_count == 0 {
        0.0
    } else {
        prefix_pixels(&layout.prefix, sweep.clamp(0.0, char_count as f64))
    };
    let text_x = if width <= region_width - FIT_MARGIN {
        (region_width - width) * 0.5
    } else {
        let max_offset = (width + SCROLL_END_SLACK - region_width + END_PADDING).max(0.0);
        let offset = (head_px - region_width * HORIZONTAL_FOCUS).clamp(0.0, max_offset);
        -offset
    };
    let clip_width = if head_px <= 0.0 {
        0.0
    } else {
        (text_x + head_px + SWEEP_REVEAL_PAD).clamp(0.0, region_width)
    };
    LaneGeometry { text_x, clip_width }
}

/// Draws one lane for the current sweep position. Both the lead row and the
/// backing-vocal row use the same clip/marquee logic, each with its own sweep.
pub(super) unsafe fn render_lane(
    lane_ui: LaneUi,
    state: &mut LaneRender,
    region_width: f64,
    sweep: f64,
    frame_y: f64,
    frame_height: f64,
) {
    let Some(layout) = state.layout.as_ref() else {
        return;
    };
    let geometry = lane_geometry(layout, sweep, region_width);
    let label_frame = objc::rect(
        geometry.text_x,
        frame_y,
        (layout.width + LABEL_EXTRA_WIDTH).max(1.0),
        frame_height,
    );
    if state.shown_x.is_nan() || (state.shown_x - geometry.text_x).abs() > 0.04 {
        msg!(
            (),
            (objc::CGRect),
            lane_ui.base_label,
            c"setFrame:",
            label_frame
        );
        msg!(
            (),
            (objc::CGRect),
            lane_ui.bright_label,
            c"setFrame:",
            label_frame
        );
        state.shown_x = geometry.text_x;
    }

    if geometry.clip_width > 0.05 {
        if state.clip_hidden
            || state.shown_clip.is_nan()
            || (state.shown_clip - geometry.clip_width).abs() > 0.04
        {
            msg!(
                (),
                (objc::CGRect),
                lane_ui.clip_view,
                c"setFrame:",
                objc::rect(0.0, 0.0, geometry.clip_width, BAR_HEIGHT)
            );
            state.shown_clip = geometry.clip_width;
        }
        if state.clip_hidden {
            set_hidden(lane_ui.clip_view, false);
            state.clip_hidden = false;
        }
    } else if !state.clip_hidden {
        set_hidden(lane_ui.clip_view, true);
        state.clip_hidden = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{lane_geometry, prefix_pixels, LaneGeometry, LineLayout};

    fn layout(widths: &[f64]) -> LineLayout {
        LineLayout {
            font: std::ptr::null_mut(),
            width: widths.last().copied().unwrap_or(0.0),
            prefix: widths.to_vec(),
        }
    }

    fn geometry(widths: &[f64], sweep: f64, region_width: f64) -> LaneGeometry {
        lane_geometry(&layout(widths), sweep, region_width)
    }

    #[test]
    fn interpolates_prefix_widths() {
        let prefix = [0.0, 9.0, 15.5, 22.0];
        assert_eq!(prefix_pixels(&prefix, -1.0), 0.0);
        assert_eq!(prefix_pixels(&prefix, 0.0), 0.0);
        assert_eq!(prefix_pixels(&prefix, 0.5), 4.5);
        assert_eq!(prefix_pixels(&prefix, 1.25), 10.625);
        assert_eq!(prefix_pixels(&prefix, 3.0), 22.0);
        assert_eq!(prefix_pixels(&prefix, 99.0), 22.0);
        assert_eq!(prefix_pixels(&[0.0], 0.5), 0.0);
    }

    #[test]
    fn short_lines_center_and_long_lines_scroll_with_the_sweep_head() {
        let centered = geometry(&[0.0, 20.0, 40.0, 60.0], 1.0, 200.0);
        assert_eq!(centered.text_x, 70.0);
        assert_eq!(centered.clip_width, 70.0 + 20.0 + 5.0);

        let wide = [0.0, 100.0, 200.0, 300.0, 400.0, 500.0];
        let at_start = geometry(&wide, 0.0, 200.0);
        assert_eq!(at_start.text_x, 0.0);
        assert_eq!(at_start.clip_width, 0.0);

        let scrolled = geometry(&wide, 4.0, 200.0);
        // Head is 400 px in; it sits at 62% of the 200 px window.
        let offset = 400.0 - 200.0 * 0.62;
        assert!((scrolled.text_x + offset).abs() < 1e-9);
        assert!((scrolled.clip_width - (-offset + 400.0 + 5.0)).abs() < 1e-9);

        let finished = geometry(&wide, 5.0, 200.0);
        assert!(finished.clip_width >= scrolled.clip_width);
        assert!(finished.clip_width <= 200.0);
    }
}

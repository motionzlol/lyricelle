//! Slot content loading and per-frame rendering for lyric lines and dots.

use crate::lyrics;
use crate::objc::{self, msg, Id};
use crate::touchbar::build::set_label_text;
use crate::touchbar::BAR_HEIGHT;

use super::views::{lyric_font, measure_text, set_dot_white, set_hidden};
use super::*;

/// Frame and style values computed for one `render_slot` pass.
enum RenderPlan {
    Text {
        text_x: f64,
        clip_width: f64,
        label_frame: objc::CGRect,
    },
    Dots {
        center_x: f64,
        whites: [f64; 3],
    },
}

pub(super) unsafe fn load_content(
    ui: &mut LyricUi,
    slot_index: usize,
    content: ActiveContent,
    lyrics: &Lyrics,
) -> bool {
    let slot_ui = ui.panel.slots[slot_index];
    let is_dots = matches!(content, ActiveContent::Dots { .. });

    let layout = if is_dots {
        set_hidden(slot_ui.base_label, true);
        set_hidden(slot_ui.clip_view, true);
        set_hidden(slot_ui.bright_label, true);
        for dot in slot_ui.dots {
            set_hidden(dot, false);
        }
        None
    } else {
        let ActiveContent::Line(index) = content else {
            return false;
        };
        let Some(line) = lyrics.lines.get(index) else {
            return false;
        };
        let layout = build_layout(&line.text, FONT_SIZE);
        set_label_text(slot_ui.base_label, &line.text);
        set_label_text(slot_ui.bright_label, &line.text);
        msg!((), (Id), slot_ui.base_label, c"setFont:", layout.font);
        msg!((), (Id), slot_ui.bright_label, c"setFont:", layout.font);
        set_hidden(slot_ui.base_label, false);
        set_hidden(slot_ui.bright_label, false);
        set_hidden(slot_ui.clip_view, true);
        for dot in slot_ui.dots {
            set_hidden(dot, true);
        }
        Some(layout)
    };

    let slot = &mut ui.slots[slot_index];
    slot.content = Some(content);
    slot.layout = layout;
    slot.hidden = true;
    slot.clip_hidden = true;
    slot.shown_alpha = f64::NAN;
    slot.shown_y = f64::NAN;
    slot.shown_x = f64::NAN;
    slot.shown_clip = f64::NAN;
    slot.shown_dots_center = f64::NAN;
    slot.dot_whites = [f64::NAN; 3];
    true
}

pub(super) unsafe fn render_slot(
    ui: &mut LyricUi,
    slot_index: usize,
    content: ActiveContent,
    lyrics: &Lyrics,
    elapsed: f64,
    alpha: f64,
    y: f64,
) {
    if ui.slots[slot_index].content != Some(content) {
        return;
    }
    let region_x = ui.region_x;
    let region_width = ui.region_width;

    if !alpha.is_finite() || alpha <= 0.002 || !y.is_finite() {
        hide_slot(ui, slot_index);
        return;
    }
    let alpha = alpha.clamp(0.0, 1.0);

    let plan = match content {
        ActiveContent::Line(index) => {
            let Some(layout) = ui.slots[slot_index].layout.as_ref() else {
                return;
            };
            let Some(line) = lyrics.lines.get(index) else {
                hide_slot(ui, slot_index);
                return;
            };
            let width = layout.width;
            let char_count = line.text.chars().count();
            let head_px = if char_count == 0 {
                0.0
            } else {
                let sweep = lyrics::sweep_position(line, elapsed).clamp(0.0, char_count as f64);
                prefix_pixels(&layout.prefix, sweep)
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
            RenderPlan::Text {
                text_x,
                clip_width,
                label_frame: objc::rect(
                    text_x,
                    TEXT_Y,
                    (width + LABEL_EXTRA_WIDTH).max(1.0),
                    TEXT_HEIGHT,
                ),
            }
        }
        ActiveContent::Dots { since, until } => {
            let progress = lyrics::dots_progress(since, until, elapsed);
            let mut whites = [0.0; 3];
            for (index, white) in whites.iter_mut().enumerate() {
                let level = dot_brightness(progress, index);
                *white = BASE_TEXT_WHITE + (BRIGHT_TEXT_WHITE - BASE_TEXT_WHITE) * level;
            }
            RenderPlan::Dots {
                center_x: region_width * 0.5,
                whites,
            }
        }
    };

    let slot_ui = ui.panel.slots[slot_index];
    let slot = &mut ui.slots[slot_index];
    if slot.hidden {
        set_hidden(slot_ui.container, false);
        slot.hidden = false;
        slot.shown_alpha = f64::NAN;
        slot.shown_y = f64::NAN;
        slot.shown_x = f64::NAN;
        slot.shown_clip = f64::NAN;
        slot.shown_dots_center = f64::NAN;
        slot.dot_whites = [f64::NAN; 3];
    }

    match plan {
        RenderPlan::Text {
            text_x,
            clip_width,
            label_frame,
        } => {
            if slot.shown_x.is_nan() || (slot.shown_x - text_x).abs() > 0.04 {
                msg!(
                    (),
                    (objc::CGRect),
                    slot_ui.base_label,
                    c"setFrame:",
                    label_frame
                );
                msg!(
                    (),
                    (objc::CGRect),
                    slot_ui.bright_label,
                    c"setFrame:",
                    label_frame
                );
                slot.shown_x = text_x;
            }

            if clip_width > 0.05 {
                if slot.clip_hidden
                    || slot.shown_clip.is_nan()
                    || (slot.shown_clip - clip_width).abs() > 0.04
                {
                    msg!(
                        (),
                        (objc::CGRect),
                        slot_ui.clip_view,
                        c"setFrame:",
                        objc::rect(0.0, 0.0, clip_width, BAR_HEIGHT)
                    );
                    slot.shown_clip = clip_width;
                }
                if slot.clip_hidden {
                    set_hidden(slot_ui.clip_view, false);
                    slot.clip_hidden = false;
                }
            } else if !slot.clip_hidden {
                set_hidden(slot_ui.clip_view, true);
                slot.clip_hidden = true;
            }
        }
        RenderPlan::Dots { center_x, whites } => {
            if slot.shown_dots_center.is_nan() || (slot.shown_dots_center - center_x).abs() > 0.04 {
                for (index, dot) in slot_ui.dots.iter().enumerate() {
                    let x = center_x + (index as f64 - 1.0) * DOT_SPACING - DOT_DIAMETER * 0.5;
                    msg!(
                        (),
                        (objc::CGRect),
                        *dot,
                        c"setFrame:",
                        objc::rect(
                            x,
                            DOT_CENTER_Y - DOT_DIAMETER * 0.5,
                            DOT_DIAMETER,
                            DOT_DIAMETER
                        )
                    );
                }
                slot.shown_dots_center = center_x;
            }
            for (index, dot) in slot_ui.dots.iter().enumerate() {
                let white = whites[index];
                if slot.dot_whites[index].is_nan() || (slot.dot_whites[index] - white).abs() > 0.003
                {
                    set_dot_white(*dot, white);
                    slot.dot_whites[index] = white;
                }
            }
        }
    }

    if slot.shown_alpha.is_nan() || (slot.shown_alpha - alpha).abs() > 0.008 {
        msg!((), (f64), slot_ui.container, c"setAlphaValue:", alpha);
        slot.shown_alpha = alpha;
    }
    if slot.shown_y.is_nan() || (slot.shown_y - y).abs() > 0.03 {
        msg!(
            (),
            (objc::CGRect),
            slot_ui.container,
            c"setFrame:",
            objc::rect(region_x, y, region_width, BAR_HEIGHT)
        );
        slot.shown_y = y;
    }
}

unsafe fn build_layout(text: &str, font_size: f64) -> LineLayout {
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

fn smoothstep(value: f64) -> f64 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

/// Brightness (0..1) of dot `index` (0..=2) for fill progress (0..1). A soft
/// front moves across the dot centers, brightening them with overlapping ramps.
fn dot_brightness(progress: f64, index: usize) -> f64 {
    let progress = progress.clamp(0.0, 1.0);
    let front = -DOT_FRONT_WIDTH + progress * (2.0 + 2.0 * DOT_FRONT_WIDTH);
    smoothstep((front - index as f64 + DOT_FRONT_WIDTH) / (2.0 * DOT_FRONT_WIDTH))
}

pub(super) fn ease_out_cubic(value: f64) -> f64 {
    let inverted = 1.0 - value.clamp(0.0, 1.0);
    1.0 - inverted * inverted * inverted
}

#[cfg(test)]
mod tests {
    use super::{dot_brightness, ease_out_cubic, prefix_pixels};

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
    fn easing_enters_quickly_and_settles_at_one() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert_eq!(ease_out_cubic(1.0), 1.0);
    }

    #[test]
    fn dots_brighten_in_a_smooth_overlapping_sweep() {
        for index in 0..3 {
            assert_eq!(dot_brightness(0.0, index), 0.0);
            assert_eq!(dot_brightness(1.0, index), 1.0);
        }
        // Halfway: first dot lit, middle dot mid-ramp, last dot still dim.
        assert_eq!(dot_brightness(0.5, 0), 1.0);
        assert!((dot_brightness(0.5, 1) - 0.5).abs() < 1e-9);
        assert_eq!(dot_brightness(0.5, 2), 0.0);
        let early = dot_brightness(0.25, 0);
        assert!(early > 0.0 && early < 1.0);
        for index in 0..3 {
            let mut previous = 0.0;
            for step in 0..=20 {
                let value = dot_brightness(step as f64 / 20.0, index);
                assert!(value >= previous);
                previous = value;
            }
        }
    }
}

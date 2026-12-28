//! Slot content loading and per-frame rendering for lyric lines (lead and
//! backing-vocal lanes) and dots.

use crate::lyrics;
use crate::objc::{self, msg};
use crate::touchbar::BAR_HEIGHT;

use super::dots::render_dots;
use super::lane::{build_layout, render_lane};
use super::views::{set_hidden, set_lane_labels_hidden, set_lane_text};
use super::*;

pub(super) unsafe fn load_content(
    ui: &mut LyricUi,
    slot_index: usize,
    content: ActiveContent,
    lyrics: &Lyrics,
) -> bool {
    let slot_ui = ui.panel.slots[slot_index];

    match content {
        ActiveContent::Dots { .. } => {
            set_lane_labels_hidden(slot_ui.lead, true);
            set_lane_labels_hidden(slot_ui.backing, true);
            set_hidden(slot_ui.lead.clip_view, true);
            set_hidden(slot_ui.backing.clip_view, true);
            for dot in slot_ui.dots {
                set_hidden(dot, false);
            }
            ui.slots[slot_index].reset(content, None, None);
        }
        ActiveContent::Line(index) => {
            let Some(line) = lyrics.lines.get(index) else {
                return false;
            };
            let stacked = line.backing.is_some();
            let lead_font_size = if stacked {
                STACKED_LEAD_FONT_SIZE
            } else {
                FONT_SIZE
            };
            let lead_layout = build_layout(&line.text, lead_font_size);
            set_lane_text(slot_ui.lead, &line.text, lead_layout.font);
            set_lane_labels_hidden(slot_ui.lead, false);
            set_hidden(slot_ui.lead.clip_view, true);

            let backing_layout = line.backing.as_ref().map(|backing| {
                let layout = build_layout(&backing.text, BACKING_FONT_SIZE);
                set_lane_text(slot_ui.backing, &backing.text, layout.font);
                layout
            });
            set_lane_labels_hidden(slot_ui.backing, backing_layout.is_none());
            set_hidden(slot_ui.backing.clip_view, true);
            for dot in slot_ui.dots {
                set_hidden(dot, true);
            }
            ui.slots[slot_index].reset(content, Some(lead_layout), backing_layout);
        }
    }
    true
}

unsafe fn ensure_visible(slot_ui: SlotUi, slot: &mut SlotRender) {
    if slot.hidden {
        set_hidden(slot_ui.container, false);
        slot.hidden = false;
        slot.shown_alpha = f64::NAN;
        slot.shown_y = f64::NAN;
        slot.lead.shown_x = f64::NAN;
        slot.lead.shown_clip = f64::NAN;
        slot.backing.shown_x = f64::NAN;
        slot.backing.shown_clip = f64::NAN;
        slot.shown_dots_center = f64::NAN;
        slot.dot_whites = [f64::NAN; 3];
    }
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
    let slot_ui = ui.panel.slots[slot_index];

    match content {
        ActiveContent::Line(index) => {
            let Some(line) = lyrics.lines.get(index) else {
                hide_slot(ui, slot_index);
                return;
            };
            let lead_sweep = lyrics::sweep_position(line, elapsed);
            let backing_sweep = line
                .backing
                .as_ref()
                .map(|backing| backing.sweep_position(elapsed));
            let slot = &mut ui.slots[slot_index];
            ensure_visible(slot_ui, slot);
            if let Some(backing_sweep) = backing_sweep {
                render_lane(
                    slot_ui.lead,
                    &mut slot.lead,
                    region_width,
                    lead_sweep,
                    STACKED_LEAD_Y,
                    STACKED_LEAD_HEIGHT,
                );
                render_lane(
                    slot_ui.backing,
                    &mut slot.backing,
                    region_width,
                    backing_sweep,
                    BACKING_Y,
                    BACKING_HEIGHT,
                );
            } else {
                render_lane(
                    slot_ui.lead,
                    &mut slot.lead,
                    region_width,
                    lead_sweep,
                    TEXT_Y,
                    TEXT_HEIGHT,
                );
            }
        }
        ActiveContent::Dots { since, until } => {
            let progress = lyrics::dots_progress(since, until, elapsed);
            let slot = &mut ui.slots[slot_index];
            ensure_visible(slot_ui, slot);
            render_dots(slot_ui.dots, slot, region_width, progress);
        }
    }

    let slot = &mut ui.slots[slot_index];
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

pub(super) fn ease_out_cubic(value: f64) -> f64 {
    let inverted = 1.0 - value.clamp(0.0, 1.0);
    1.0 - inverted * inverted * inverted
}

#[cfg(test)]
mod tests {
    use super::ease_out_cubic;

    #[test]
    fn easing_enters_quickly_and_settles_at_one() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert_eq!(ease_out_cubic(1.0), 1.0);
    }
}

//! Lyric area of the Touch Bar: one sweeping line (plus an optional second
//! lane for a parenthetical backing vocal) or a three-dot instrumental break,
//! shown in two alternating slots that cross-fade on content changes.
//! Each lane stacks a dim base label and a white label clipped to its own
//! sweep head.

mod dots;
mod lane;
mod render;
mod views;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::lyrics::{ActiveContent, Lyrics, LyricsStatus};
use crate::objc::{self, msg, Id};
use crate::sync::lock_or_recover;

use crate::touchbar::build::set_label_text;
use lane::LineLayout;
use render::{ease_out_cubic, load_content, render_slot};
pub(super) use views::build;
use views::{begin_layer_transaction, commit_layer_transaction, set_hidden};

const FONT_SIZE: f64 = 18.0;
const STACKED_LEAD_FONT_SIZE: f64 = 14.0;
const BACKING_FONT_SIZE: f64 = 11.0;
const FONT_WEIGHT_SEMIBOLD: f64 = 0.3;

const TEXT_Y: f64 = 3.0;
const TEXT_HEIGHT: f64 = 24.0;
/// Two-lane mode stacks a compact lead row above a smaller backing-vocal row.
const STACKED_LEAD_Y: f64 = 14.0;
const STACKED_LEAD_HEIGHT: f64 = 16.0;
const BACKING_Y: f64 = 0.0;
const BACKING_HEIGHT: f64 = 14.0;

const BASE_TEXT_WHITE: f64 = 0.36;
const BRIGHT_TEXT_WHITE: f64 = 1.0;
const STATUS_TEXT_WHITE: f64 = 0.42;
const STATUS_FONT_SIZE: f64 = 14.0;
const STATUS_FONT_WEIGHT_MEDIUM: f64 = 0.23;

const ALIGN_CENTER: i64 = 2;
const LINE_BREAK_CLIPPING: i64 = 2;

/// Longest content transition; capped so a line's fade ends by its sung start.
const TRANSITION_SECONDS: f64 = 0.42;
const SLIDE_DISTANCE: f64 = 8.0;
/// Outgoing content leaves over the first 42% of the transition.
const EXIT_PORTION: f64 = 0.42;

const STATUS_LOADING: &str = "Finding lyrics…";
const STATUS_UNAVAILABLE: &str = "No synced lyrics";
const STATUS_FAILED: &str = "Could not load lyrics";
const STATUS_INSTRUMENTAL: &str = "Instrumental";

#[derive(Clone, Copy)]
struct LaneUi {
    base_label: Id,
    clip_view: Id,
    bright_label: Id,
}

unsafe impl Send for LaneUi {}

#[derive(Clone, Copy)]
struct SlotUi {
    container: Id,
    lead: LaneUi,
    backing: LaneUi,
    dots: [Id; 3],
}

unsafe impl Send for SlotUi {}

struct LaneRender {
    layout: Option<LineLayout>,
    clip_hidden: bool,
    shown_x: f64,
    shown_clip: f64,
}

impl LaneRender {
    fn new(layout: Option<LineLayout>) -> Self {
        Self {
            layout,
            clip_hidden: true,
            shown_x: f64::NAN,
            shown_clip: f64::NAN,
        }
    }
}

struct SlotRender {
    content: Option<ActiveContent>,
    lead: LaneRender,
    backing: LaneRender,
    hidden: bool,
    shown_alpha: f64,
    shown_y: f64,
    shown_dots_center: f64,
    dot_whites: [f64; 3],
}

impl SlotRender {
    fn empty() -> Self {
        Self {
            content: None,
            lead: LaneRender::new(None),
            backing: LaneRender::new(None),
            hidden: true,
            shown_alpha: f64::NAN,
            shown_y: f64::NAN,
            shown_dots_center: f64::NAN,
            dot_whites: [f64::NAN; 3],
        }
    }

    fn reset(
        &mut self,
        content: ActiveContent,
        lead: Option<LineLayout>,
        backing: Option<LineLayout>,
    ) {
        self.content = Some(content);
        self.lead = LaneRender::new(lead);
        self.backing = LaneRender::new(backing);
        self.hidden = true;
        self.shown_alpha = f64::NAN;
        self.shown_y = f64::NAN;
        self.shown_dots_center = f64::NAN;
        self.dot_whites = [f64::NAN; 3];
    }
}

#[derive(Clone, Copy)]
struct Transition {
    from_slot: Option<usize>,
    from: Option<ActiveContent>,
    to_slot: usize,
    to: ActiveContent,
    started: Instant,
    duration: f64,
}

struct PanelUi {
    slots: [SlotUi; 2],
    status_label: Id,
    status_font: Id,
}

unsafe impl Send for PanelUi {}

struct LyricUi {
    panel: PanelUi,
    status: Arc<LyricsStatus>,
    region_x: f64,
    region_width: f64,
    rest_slot: Option<usize>,
    rest_content: Option<ActiveContent>,
    transition: Option<Transition>,
    slots: [SlotRender; 2],
    status_text: String,
    status_hidden: bool,
}

static LYRIC: Mutex<Option<LyricUi>> = Mutex::new(None);

/// Moves/resizes the lyric area. Slot frames are relative to the region, so
/// the next `refresh` re-applies them.
pub(super) fn set_region(region_x: f64, region_width: f64) {
    let mut guard = lock_or_recover(&LYRIC);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let region_x = region_x.max(0.0);
    let region_width = region_width.max(40.0);
    if (ui.region_x - region_x).abs() < 0.01 && (ui.region_width - region_width).abs() < 0.01 {
        return;
    }
    ui.region_x = region_x;
    ui.region_width = region_width;
    for slot in &mut ui.slots {
        slot.lead.shown_x = f64::NAN;
        slot.lead.shown_clip = f64::NAN;
        slot.backing.shown_x = f64::NAN;
        slot.backing.shown_clip = f64::NAN;
        slot.shown_y = f64::NAN;
        slot.shown_dots_center = f64::NAN;
    }
    unsafe {
        begin_layer_transaction();
        msg!(
            (),
            (objc::CGRect),
            ui.panel.status_label,
            c"setFrame:",
            objc::rect(region_x, TEXT_Y, region_width, TEXT_HEIGHT)
        );
        commit_layer_transaction();
    }
}

/// Sets the lyrics state and hides the current content until the next `refresh`.
pub(super) fn set_status(status: LyricsStatus) {
    let mut guard = lock_or_recover(&LYRIC);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    ui.status = Arc::new(status);
    ui.rest_slot = None;
    ui.rest_content = None;
    ui.transition = None;
    for slot in &mut ui.slots {
        slot.content = None;
        slot.lead.layout = None;
        slot.backing.layout = None;
    }
    unsafe {
        begin_layer_transaction();
        hide_all_slots(ui);
        hide_status_label(ui);
        commit_layer_transaction();
    }
}

/// Resets the lyric views when the Touch Bar is torn down.
pub(super) fn reset() {
    let mut guard = lock_or_recover(&LYRIC);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    ui.status = Arc::new(LyricsStatus::Idle);
    ui.rest_slot = None;
    ui.rest_content = None;
    ui.transition = None;
    for slot in &mut ui.slots {
        slot.content = None;
        slot.lead.layout = None;
        slot.backing.layout = None;
    }
    unsafe {
        begin_layer_transaction();
        hide_all_slots(ui);
        hide_status_label(ui);
        commit_layer_transaction();
    }
}

/// Whether 60 fps updates are needed: either a slide/fade transition is still
/// settling (even while paused), or word-synced/line-synced lyrics are ready
/// while playback is running.
fn animation_needed(is_ready: bool, playing: bool, has_transition: bool) -> bool {
    has_transition || (is_ready && playing)
}

/// Reports whether the lyric area currently needs 60 fps refresh ticks.
pub(super) fn needs_animation(playing: bool) -> bool {
    let guard = lock_or_recover(&LYRIC);
    let Some(ui) = guard.as_ref() else {
        return false;
    };
    let is_ready = matches!(&*ui.status, LyricsStatus::Ready(_));
    animation_needed(is_ready, playing, ui.transition.is_some())
}

/// Advances the sweep, dots, marquee, and transitions for the current clock.
pub(super) fn refresh(elapsed: Option<f64>, duration: f64, now: Instant) {
    let mut guard = lock_or_recover(&LYRIC);
    let Some(ui) = guard.as_mut() else {
        return;
    };
    let status = Arc::clone(&ui.status);

    unsafe {
        begin_layer_transaction();
        match &*status {
            LyricsStatus::Ready(lyrics) => {
                hide_status_label(ui);
                refresh_ready(ui, lyrics, elapsed.unwrap_or(0.0), duration, now);
            }
            LyricsStatus::Loading => {
                hide_all_slots(ui);
                show_status_label(ui, STATUS_LOADING);
            }
            LyricsStatus::Instrumental => {
                hide_all_slots(ui);
                show_status_label(ui, STATUS_INSTRUMENTAL);
            }
            LyricsStatus::Unavailable => {
                hide_all_slots(ui);
                show_status_label(ui, STATUS_UNAVAILABLE);
            }
            LyricsStatus::Failed => {
                hide_all_slots(ui);
                show_status_label(ui, STATUS_FAILED);
            }
            LyricsStatus::Idle => {
                hide_all_slots(ui);
                hide_status_label(ui);
            }
        }
        commit_layer_transaction();
    }
}

unsafe fn refresh_ready(
    ui: &mut LyricUi,
    lyrics: &Lyrics,
    elapsed: f64,
    duration: f64,
    now: Instant,
) {
    let Some(target) = lyrics.active_content(elapsed, duration) else {
        hide_all_slots(ui);
        ui.rest_slot = None;
        ui.rest_content = None;
        ui.transition = None;
        return;
    };

    if let Some(transition) = ui.transition {
        if target != transition.to {
            // Content changed mid-transition (seek or rapid line): settle on what
            // was entering and animate from there.
            ui.rest_slot = Some(transition.to_slot);
            ui.rest_content = Some(transition.to);
            ui.transition = None;
            if let Some(from) = transition.from_slot {
                if from != transition.to_slot {
                    hide_slot(ui, from);
                }
            }
        } else {
            if transition_progress(&transition, now) < 1.0 {
                render_transition(ui, lyrics, elapsed, transition, now);
                return;
            }
            ui.rest_slot = Some(transition.to_slot);
            ui.rest_content = Some(transition.to);
            ui.transition = None;
            if let Some(from) = transition.from_slot {
                if from != transition.to_slot {
                    hide_slot(ui, from);
                }
            }
        }
    }

    if ui.rest_content != Some(target) {
        let from_slot = ui.rest_slot.filter(|_| ui.rest_content.is_some());
        let from_content = ui.rest_content;
        let to_slot = from_slot.map(|slot| 1 - slot).unwrap_or(0);
        if !load_content(ui, to_slot, target, lyrics) {
            hide_slot(ui, to_slot);
            ui.rest_slot = None;
            ui.rest_content = None;
            return;
        }
        let transition = Transition {
            from_slot,
            from: from_content,
            to_slot,
            to: target,
            started: now,
            duration: transition_duration(target, lyrics, elapsed),
        };
        ui.transition = Some(transition);
        render_transition(ui, lyrics, elapsed, transition, now);
        return;
    }

    if let (Some(slot), Some(content)) = (ui.rest_slot, ui.rest_content) {
        render_slot(ui, slot, content, lyrics, elapsed, 1.0, 0.0);
        hide_slot(ui, 1 - slot);
    }
}

// lines fade in by their sung start; back-to-back or overlapping lines swap
// right away instead of arriving late
fn transition_duration(to: ActiveContent, lyrics: &Lyrics, elapsed: f64) -> f64 {
    match to {
        ActiveContent::Line(index) => lyrics.lines.get(index).map_or(TRANSITION_SECONDS, |line| {
            (line.start - elapsed).clamp(0.0, TRANSITION_SECONDS)
        }),
        ActiveContent::Dots { .. } => TRANSITION_SECONDS,
    }
}

fn transition_progress(transition: &Transition, now: Instant) -> f64 {
    if transition.duration <= 0.0 {
        return 1.0;
    }
    (now.saturating_duration_since(transition.started)
        .as_secs_f64()
        / transition.duration.max(0.001))
    .clamp(0.0, 1.0)
}

unsafe fn render_transition(
    ui: &mut LyricUi,
    lyrics: &Lyrics,
    elapsed: f64,
    transition: Transition,
    now: Instant,
) {
    let raw = transition_progress(&transition, now);
    let leave_progress = (raw / EXIT_PORTION).clamp(0.0, 1.0);
    let leave = leave_progress * leave_progress * (3.0 - 2.0 * leave_progress);
    let enter = ease_out_cubic(raw);

    if let (Some(slot), Some(content)) = (transition.from_slot, transition.from) {
        render_slot(
            ui,
            slot,
            content,
            lyrics,
            elapsed,
            1.0 - leave,
            SLIDE_DISTANCE * leave,
        );
    }
    render_slot(
        ui,
        transition.to_slot,
        transition.to,
        lyrics,
        elapsed,
        enter,
        -SLIDE_DISTANCE * (1.0 - enter),
    );
}

unsafe fn hide_slot(ui: &mut LyricUi, slot_index: usize) {
    let slot_ui = ui.panel.slots[slot_index];
    let slot = &mut ui.slots[slot_index];
    if !slot.hidden {
        set_hidden(slot_ui.container, true);
        slot.hidden = true;
    }
    if !slot.lead.clip_hidden {
        set_hidden(slot_ui.lead.clip_view, true);
        slot.lead.clip_hidden = true;
    }
    if !slot.backing.clip_hidden {
        set_hidden(slot_ui.backing.clip_view, true);
        slot.backing.clip_hidden = true;
    }
}

unsafe fn hide_all_slots(ui: &mut LyricUi) {
    hide_slot(ui, 0);
    hide_slot(ui, 1);
}

unsafe fn show_status_label(ui: &mut LyricUi, text: &str) {
    if ui.status_text != text {
        set_label_text(ui.panel.status_label, text);
        ui.status_text.clear();
        ui.status_text.push_str(text);
    }
    if ui.status_hidden {
        msg!(
            (),
            (Id),
            ui.panel.status_label,
            c"setFont:",
            ui.panel.status_font
        );
        set_hidden(ui.panel.status_label, false);
        ui.status_hidden = false;
    }
}

unsafe fn hide_status_label(ui: &mut LyricUi) {
    if !ui.status_hidden {
        set_hidden(ui.panel.status_label, true);
        ui.status_hidden = true;
    }
}

#[cfg(test)]
mod tests {
    use super::{animation_needed, transition_duration, TRANSITION_SECONDS};
    use crate::lyrics::{ActiveContent, LyricLine, Lyrics};

    fn lyrics_with_line_start(start: f64) -> Lyrics {
        Lyrics {
            lines: vec![LyricLine {
                text: "hi".into(),
                start,
                end: start + 1.0,
                words: Vec::new(),
                backing: None,
            }],
            word_synced: false,
        }
    }

    #[test]
    fn animation_runs_for_playing_lyrics_or_an_unfinished_transition() {
        assert!(animation_needed(true, true, false));
        assert!(animation_needed(false, false, true));
        assert!(animation_needed(false, true, true));
        assert!(!animation_needed(true, false, false));
        assert!(!animation_needed(false, true, false));
        assert!(!animation_needed(false, false, false));
    }

    #[test]
    fn line_transition_finishes_by_its_sung_start() {
        let lyrics = lyrics_with_line_start(10.0);
        let target = ActiveContent::Line(0);
        assert_eq!(
            transition_duration(target, &lyrics, 9.45),
            TRANSITION_SECONDS
        );
        assert!((transition_duration(target, &lyrics, 9.8) - 0.2).abs() < 1e-9);
        assert_eq!(transition_duration(target, &lyrics, 10.0), 0.0);
        assert_eq!(transition_duration(target, &lyrics, 10.5), 0.0);
    }

    #[test]
    fn dots_keep_the_full_transition() {
        let lyrics = lyrics_with_line_start(10.0);
        let target = ActiveContent::Dots {
            since: 0.0,
            until: 9.45,
        };
        assert_eq!(
            transition_duration(target, &lyrics, 0.0),
            TRANSITION_SECONDS
        );
    }
}

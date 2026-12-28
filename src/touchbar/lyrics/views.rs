//! AppKit view creation and low-level property helpers for the lyric area.

use crate::lyrics::LyricsStatus;
use crate::objc::{self, c_bool, class, msg, Id};
use crate::touchbar::build::{make_label, set_label_text};
use crate::touchbar::{ALIGN_LEFT, BAR_HEIGHT};

use super::dots::{DOT_CENTER_Y, DOT_DIAMETER, DOT_SPACING};
use super::*;

pub(crate) unsafe fn build(surface: Id, region_x: f64, region_width: f64) {
    let status_font = msg!(
        Id,
        (f64, f64),
        class(c"NSFont"),
        c"systemFontOfSize:weight:",
        STATUS_FONT_SIZE,
        STATUS_FONT_WEIGHT_MEDIUM
    );
    let status_color = color_with_white(STATUS_TEXT_WHITE);
    let status_label = make_label(
        "",
        status_font,
        status_color,
        ALIGN_CENTER,
        objc::rect(region_x, TEXT_Y, region_width, TEXT_HEIGHT),
        false,
    );
    set_single_line(status_label);
    set_hidden(status_label, true);
    msg!((), (Id), surface, c"addSubview:", status_label);

    let dim_color = color_with_white(BASE_TEXT_WHITE);
    let bright_color = color_with_white(BRIGHT_TEXT_WHITE);
    let base_font = lyric_font(FONT_SIZE);
    let mut slot_views = Vec::with_capacity(2);

    for _ in 0..2 {
        let container = make_view(region_x, 0.0, region_width, BAR_HEIGHT);
        msg!((), (objc::Bool), container, c"setWantsLayer:", c_bool(true));
        let layer: Id = msg!(Id, (), container, c"layer");
        msg!((), (objc::Bool), layer, c"setMasksToBounds:", c_bool(true));

        let lead = make_lane(container, base_font, dim_color, bright_color);
        let backing = make_lane(container, base_font, dim_color, bright_color);
        set_lane_labels_hidden(backing, true);

        let mut dots = [std::ptr::null_mut(); 3];
        for (index, dot_slot) in dots.iter_mut().enumerate() {
            let center_x = region_width * 0.5 + (index as f64 - 1.0) * DOT_SPACING;
            let dot = make_view(
                center_x - DOT_DIAMETER * 0.5,
                DOT_CENTER_Y - DOT_DIAMETER * 0.5,
                DOT_DIAMETER,
                DOT_DIAMETER,
            );
            msg!((), (objc::Bool), dot, c"setWantsLayer:", c_bool(true));
            let dot_layer: Id = msg!(Id, (), dot, c"layer");
            msg!(
                (),
                (f64),
                dot_layer,
                c"setCornerRadius:",
                DOT_DIAMETER * 0.5
            );
            msg!(
                (),
                (objc::Bool),
                dot_layer,
                c"setMasksToBounds:",
                c_bool(true)
            );
            set_dot_white(dot, BASE_TEXT_WHITE);
            set_hidden(dot, true);
            msg!((), (Id), container, c"addSubview:", dot);
            *dot_slot = dot;
        }

        set_hidden(container, true);
        msg!((), (Id), surface, c"addSubview:", container);

        slot_views.push(SlotUi {
            container,
            lead,
            backing,
            dots,
        });
    }

    let [first, second]: [SlotUi; 2] = match slot_views.try_into() {
        Ok(slots) => slots,
        Err(_) => return,
    };

    *lock_or_recover(&LYRIC) = Some(LyricUi {
        panel: PanelUi {
            slots: [first, second],
            status_label,
            status_font,
        },
        status: Arc::new(LyricsStatus::Idle),
        region_x,
        region_width,
        rest_slot: None,
        rest_content: None,
        transition: None,
        slots: [SlotRender::empty(), SlotRender::empty()],
        status_text: String::new(),
        status_hidden: true,
    });
}

unsafe fn make_lane(container: Id, base_font: Id, dim_color: Id, bright_color: Id) -> LaneUi {
    let base_label = make_label(
        "",
        base_font,
        dim_color,
        ALIGN_LEFT,
        objc::rect(0.0, TEXT_Y, 1.0, TEXT_HEIGHT),
        false,
    );
    set_single_line(base_label);

    let clip_view = make_view(0.0, 0.0, 0.0, BAR_HEIGHT);
    msg!((), (objc::Bool), clip_view, c"setWantsLayer:", c_bool(true));
    let clip_layer: Id = msg!(Id, (), clip_view, c"layer");
    msg!(
        (),
        (objc::Bool),
        clip_layer,
        c"setMasksToBounds:",
        c_bool(true)
    );
    set_hidden(clip_view, true);

    let bright_label = make_label(
        "",
        base_font,
        bright_color,
        ALIGN_LEFT,
        objc::rect(0.0, TEXT_Y, 1.0, TEXT_HEIGHT),
        false,
    );
    set_single_line(bright_label);

    msg!((), (Id), clip_view, c"addSubview:", bright_label);
    msg!((), (Id), container, c"addSubview:", base_label);
    msg!((), (Id), container, c"addSubview:", clip_view);

    LaneUi {
        base_label,
        clip_view,
        bright_label,
    }
}

pub(super) unsafe fn set_lane_labels_hidden(lane: LaneUi, hidden: bool) {
    set_hidden(lane.base_label, hidden);
    set_hidden(lane.bright_label, hidden);
}

pub(super) unsafe fn set_lane_text(lane: LaneUi, text: &str, font: Id) {
    set_label_text(lane.base_label, text);
    set_label_text(lane.bright_label, text);
    msg!((), (Id), lane.base_label, c"setFont:", font);
    msg!((), (Id), lane.bright_label, c"setFont:", font);
}

pub(super) unsafe fn measure_text(text: &str, font: Id) -> f64 {
    let string = objc::nsstring(text);
    let attributes = msg!(Id, (), class(c"NSMutableDictionary"), c"dictionary");
    msg!(
        (),
        (Id, Id),
        attributes,
        c"setObject:forKey:",
        font,
        objc::NSFontAttributeName
    );
    let size: objc::CGSize = msg!(
        objc::CGSize,
        (Id),
        string,
        c"sizeWithAttributes:",
        attributes
    );
    msg!((), (), string, c"release");
    if size.width.is_finite() && size.width > 0.0 {
        size.width
    } else {
        0.0
    }
}

pub(super) unsafe fn lyric_font(size: f64) -> Id {
    msg!(
        Id,
        (f64, f64),
        class(c"NSFont"),
        c"systemFontOfSize:weight:",
        size,
        FONT_WEIGHT_SEMIBOLD
    )
}

unsafe fn color_with_white(white: f64) -> Id {
    msg!(
        Id,
        (f64, f64),
        class(c"NSColor"),
        c"colorWithWhite:alpha:",
        white,
        1.0
    )
}

unsafe fn make_view(x: f64, y: f64, width: f64, height: f64) -> Id {
    msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(x, y, width, height)
    )
}

pub(super) unsafe fn set_hidden(view: Id, hidden: bool) {
    msg!((), (objc::Bool), view, c"setHidden:", c_bool(hidden));
}

unsafe fn set_single_line(label: Id) {
    msg!(
        (),
        (objc::Bool),
        label,
        c"setUsesSingleLineMode:",
        c_bool(true)
    );
    msg!((), (i64), label, c"setLineBreakMode:", LINE_BREAK_CLIPPING);
}

pub(super) unsafe fn begin_layer_transaction() {
    let transaction = class(c"CATransaction");
    msg!((), (), transaction, c"begin");
    msg!(
        (),
        (objc::Bool),
        transaction,
        c"setDisableActions:",
        c_bool(true)
    );
}

pub(super) unsafe fn commit_layer_transaction() {
    msg!((), (), class(c"CATransaction"), c"commit");
}

pub(super) unsafe fn set_dot_white(dot: Id, white: f64) {
    let layer: Id = msg!(Id, (), dot, c"layer");
    let color = objc::CGColorCreateGenericGray(white.clamp(0.0, 1.0), 1.0);
    if !color.is_null() {
        msg!((), (Id), layer, c"setBackgroundColor:", color);
        objc::CGColorRelease(color);
    }
}

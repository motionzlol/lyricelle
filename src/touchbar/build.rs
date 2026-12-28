//! AppKit construction of the Touch Bar views and control strip item.

use std::ffi::CStr;

use crate::objc::{self, c_bool, class, msg, Id};

use super::*;

pub(super) unsafe fn build_state(api: PrivateApi, delegate: Id, idle_text: &str) -> State {
    let strip_identifier = objc::nsstring(STRIP_IDENTIFIER);
    let main_identifier = objc::nsstring(MAIN_IDENTIFIER);
    let escape_identifier = objc::nsstring(ESCAPE_IDENTIFIER);

    let strip_button = make_button(STRIP_BUTTON_TITLE, delegate, c"showBar:");
    let strip_font = msg!(
        Id,
        (f64),
        class(c"NSFont"),
        c"boldSystemFontOfSize:",
        STRIP_FONT_SIZE
    );
    msg!((), (Id), strip_button, c"setFont:", strip_font);
    msg!(
        (),
        (objc::CGRect),
        strip_button,
        c"setFrame:",
        objc::rect(0.0, 0.0, STRIP_BUTTON_WIDTH, BAR_HEIGHT)
    );
    let strip_accessibility = objc::nsstring(STRIP_BUTTON_ACCESSIBILITY_LABEL);
    msg!(
        (),
        (Id),
        strip_button,
        c"setAccessibilityLabel:",
        strip_accessibility
    );
    let strip_item = make_custom_item(strip_identifier, strip_button);

    let container = msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(0.0, 0.0, BAR_CONTENT_WIDTH, BAR_HEIGHT)
    );

    let media_surface = msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(0.0, 0.0, GESTURE_AREA_WIDTH, BAR_HEIGHT)
    );
    msg!(
        (),
        (u64),
        media_surface,
        c"setAllowedTouchTypes:",
        TOUCH_TYPE_DIRECT
    );
    let gesture_accessibility = objc::nsstring(GESTURE_AREA_ACCESSIBILITY_LABEL);
    msg!(
        (),
        (Id),
        media_surface,
        c"setAccessibilityLabel:",
        gesture_accessibility
    );

    let pan = msg!(
        Id,
        (Id, objc::Sel),
        msg!(Id, (), class(c"NSPanGestureRecognizer"), c"alloc"),
        c"initWithTarget:action:",
        delegate,
        objc::sel(c"mediaPan:")
    );
    msg!((), (u64), pan, c"setAllowedTouchTypes:", TOUCH_TYPE_DIRECT);
    msg!((), (i64), pan, c"setNumberOfTouchesRequired:", ONE_TOUCH);
    msg!((), (Id), media_surface, c"addGestureRecognizer:", pan);

    let tap = msg!(
        Id,
        (Id, objc::Sel),
        msg!(Id, (), class(c"NSClickGestureRecognizer"), c"alloc"),
        c"initWithTarget:action:",
        delegate,
        objc::sel(c"mediaTap:")
    );
    msg!((), (u64), tap, c"setAllowedTouchTypes:", TOUCH_TYPE_DIRECT);
    msg!((), (i64), tap, c"setNumberOfTouchesRequired:", ONE_TOUCH);
    msg!((), (Id), media_surface, c"addGestureRecognizer:", tap);

    let artwork_box = msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(ARTWORK_X, ARTWORK_TOP, ARTWORK_SIZE, ARTWORK_SIZE)
    );
    msg!(
        (),
        (objc::Bool),
        artwork_box,
        c"setWantsLayer:",
        c_bool(true)
    );
    let box_layer: Id = msg!(Id, (), artwork_box, c"layer");
    let box_bg = color_with_white(ARTWORK_BG_WHITE, ALPHA_ONE);
    let box_bg_color: Id = msg!(Id, (), box_bg, c"CGColor");
    let border = color_with_white(ARTWORK_BORDER_WHITE, ARTWORK_BORDER_ALPHA);
    let border_color: Id = msg!(Id, (), border, c"CGColor");
    msg!(
        (),
        (f64),
        box_layer,
        c"setCornerRadius:",
        ARTWORK_CORNER_RADIUS
    );
    msg!(
        (),
        (objc::Bool),
        box_layer,
        c"setMasksToBounds:",
        c_bool(true)
    );
    msg!((), (Id), box_layer, c"setBackgroundColor:", box_bg_color);
    msg!(
        (),
        (f64),
        box_layer,
        c"setBorderWidth:",
        ARTWORK_BORDER_WIDTH
    );
    msg!((), (Id), box_layer, c"setBorderColor:", border_color);

    let artwork_view = msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSImageView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(0.0, 0.0, ARTWORK_SIZE, ARTWORK_SIZE)
    );
    msg!(
        (),
        (i64),
        artwork_view,
        c"setImageScaling:",
        IMAGE_SCALE_AXES_INDEPENDENTLY
    );
    msg!(
        (),
        (objc::Bool),
        artwork_view,
        c"setWantsLayer:",
        c_bool(true)
    );
    let image_layer: Id = msg!(Id, (), artwork_view, c"layer");
    msg!(
        (),
        (f64),
        image_layer,
        c"setCornerRadius:",
        ARTWORK_CORNER_RADIUS
    );
    msg!(
        (),
        (objc::Bool),
        image_layer,
        c"setMasksToBounds:",
        c_bool(true)
    );
    msg!(
        (),
        (f64),
        image_layer,
        c"setBorderWidth:",
        ARTWORK_BORDER_WIDTH
    );
    msg!((), (Id), image_layer, c"setBorderColor:", border_color);
    msg!((), (Id), artwork_box, c"addSubview:", artwork_view);

    let placeholder_font = msg!(
        Id,
        (f64),
        class(c"NSFont"),
        c"boldSystemFontOfSize:",
        PLACEHOLDER_FONT_SIZE
    );
    let placeholder_color = color_with_white(PLACEHOLDER_TEXT_WHITE, ALPHA_ONE);
    let artwork_placeholder = make_label(
        ARTWORK_PLACEHOLDER,
        placeholder_font,
        placeholder_color,
        ALIGN_CENTER,
        objc::rect(0.0, 0.0, ARTWORK_SIZE, ARTWORK_SIZE),
        false,
    );
    // NSTextField places its line fragment at the top of the frame. Size the
    // label to its intrinsic line height and center that band in the cover box
    // so the note sits visually in the middle.
    let placeholder_size: objc::CGSize = msg!(
        objc::CGSize,
        (),
        artwork_placeholder,
        c"intrinsicContentSize"
    );
    if placeholder_size.height.is_finite() && placeholder_size.height > 0.0 {
        let height = placeholder_size.height.min(ARTWORK_SIZE);
        msg!(
            (),
            (objc::CGRect),
            artwork_placeholder,
            c"setFrame:",
            objc::rect(
                0.0,
                centered_label_y(ARTWORK_SIZE, height),
                ARTWORK_SIZE,
                height
            )
        );
    }
    msg!((), (Id), artwork_box, c"addSubview:", artwork_placeholder);

    let white = msg!(Id, (), class(c"NSColor"), c"whiteColor");
    let title_font = msg!(
        Id,
        (f64),
        class(c"NSFont"),
        c"boldSystemFontOfSize:",
        TITLE_FONT_SIZE
    );
    let title_label = make_label(
        "",
        title_font,
        white,
        ALIGN_LEFT,
        objc::rect(NOW_TEXT_X, TITLE_TOP, NOW_TEXT_MAX_WIDTH, TITLE_HEIGHT),
        true,
    );

    let artist_font = msg!(
        Id,
        (f64),
        class(c"NSFont"),
        c"systemFontOfSize:",
        ARTIST_FONT_SIZE
    );
    let artist_color = color_with_white(ARTIST_TEXT_WHITE, ALPHA_ONE);
    let artist_label = make_label(
        "",
        artist_font,
        artist_color,
        ALIGN_LEFT,
        objc::rect(NOW_TEXT_X, ARTIST_BOTTOM, NOW_TEXT_MAX_WIDTH, ARTIST_HEIGHT),
        true,
    );

    let time_font = msg!(
        Id,
        (f64, f64),
        class(c"NSFont"),
        c"monospacedDigitSystemFontOfSize:weight:",
        TIME_FONT_SIZE,
        TIME_FONT_WEIGHT_REGULAR
    );
    let time_color = color_with_white(TIME_TEXT_WHITE, ALPHA_ONE);
    let time_label = make_label(
        "",
        time_font,
        time_color,
        ALIGN_RIGHT,
        objc::rect(
            TIME_LABEL_X,
            TIME_LABEL_Y,
            TIME_LABEL_WIDTH,
            TIME_LABEL_HEIGHT,
        ),
        false,
    );

    msg!((), (Id), media_surface, c"addSubview:", artwork_box);
    msg!((), (Id), media_surface, c"addSubview:", title_label);
    msg!((), (Id), media_surface, c"addSubview:", artist_label);
    msg!((), (Id), media_surface, c"addSubview:", time_label);
    lyrics::build(media_surface, LYRIC_X, LYRIC_WIDTH);
    msg!((), (Id), container, c"addSubview:", media_surface);

    let close_button = make_button(CLOSE_BUTTON_TITLE, delegate, c"closeBar:");
    let close_font = msg!(
        Id,
        (f64),
        class(c"NSFont"),
        c"systemFontOfSize:",
        CLOSE_FONT_SIZE
    );
    msg!((), (Id), close_button, c"setFont:", close_font);
    let bezel = color_with_white(CLOSE_BEVEL_WHITE, ALPHA_ONE);
    msg!((), (Id), close_button, c"setBezelColor:", bezel);
    msg!(
        (),
        (objc::CGRect),
        close_button,
        c"setFrame:",
        objc::rect(CLOSE_BUTTON_X, 0.0, CLOSE_BUTTON_WIDTH, BAR_HEIGHT)
    );
    let close_accessibility = objc::nsstring(CLOSE_BUTTON_ACCESSIBILITY_LABEL);
    msg!(
        (),
        (Id),
        close_button,
        c"setAccessibilityLabel:",
        close_accessibility
    );
    msg!((), (Id), container, c"addSubview:", close_button);
    let main_item = make_custom_item(main_identifier, container);

    // A zero-width hidden item takes over the system Escape slot.
    let empty_view = msg!(
        Id,
        (objc::CGRect),
        msg!(Id, (), class(c"NSView"), c"alloc"),
        c"initWithFrame:",
        objc::rect(0.0, 0.0, 0.0, BAR_HEIGHT)
    );
    msg!((), (objc::Bool), empty_view, c"setHidden:", c_bool(true));
    let empty_item = make_custom_item(escape_identifier, empty_view);

    // templateItems resolves the custom identifiers without an NSTouchBarDelegate.
    let template_items: [Id; 2] = [main_item, empty_item];
    let template_set = msg!(
        Id,
        (*const Id, usize),
        class(c"NSSet"),
        c"setWithObjects:count:",
        template_items.as_ptr(),
        template_items.len()
    );

    // small margin | full-width main item | small margin
    let edge_margin = objc::NSTouchBarItemIdentifierFixedSpaceSmall;
    let item_order: [Id; 3] = [edge_margin, main_identifier, edge_margin];
    let default_identifiers = msg!(
        Id,
        (*const Id, usize),
        class(c"NSArray"),
        c"arrayWithObjects:count:",
        item_order.as_ptr(),
        item_order.len()
    );

    let bar = msg!(
        Id,
        (),
        msg!(Id, (), class(c"NSTouchBar"), c"alloc"),
        c"init"
    );
    msg!((), (Id), bar, c"setTemplateItems:", template_set);
    msg!(
        (),
        (Id),
        bar,
        c"setDefaultItemIdentifiers:",
        default_identifiers
    );
    msg!(
        (),
        (Id),
        bar,
        c"setEscapeKeyReplacementItemIdentifier:",
        escape_identifier
    );

    State {
        api,
        bar,
        strip_item,
        strip_identifier,
        artwork_view,
        artwork_placeholder,
        title_label,
        artist_label,
        title_font,
        artist_font,
        time_label,
        idle_text: objc::nsstring(idle_text),
    }
}

pub(super) unsafe fn set_label_text(label: Id, text: &str) {
    let string = objc::nsstring(text);
    msg!((), (Id), label, c"setStringValue:", string);
    msg!((), (), string, c"release");
}

pub(super) unsafe fn make_label(
    text: &str,
    font: Id,
    color: Id,
    alignment: i64,
    frame: objc::CGRect,
    truncate: bool,
) -> Id {
    let label = msg!(
        Id,
        (Id),
        class(c"NSTextField"),
        c"labelWithString:",
        objc::nsstring(text)
    );
    msg!((), (Id), label, c"setFont:", font);
    msg!((), (Id), label, c"setTextColor:", color);
    msg!((), (i64), label, c"setAlignment:", alignment);
    msg!((), (objc::CGRect), label, c"setFrame:", frame);
    if truncate {
        msg!(
            (),
            (objc::Bool),
            label,
            c"setUsesSingleLineMode:",
            c_bool(true)
        );
        msg!(
            (),
            (i64),
            label,
            c"setLineBreakMode:",
            LINE_BREAK_TRUNCATE_TAIL
        );
    }
    label
}

/// Y origin that vertically centers a line-height band in the cover box.
fn centered_label_y(container_height: f64, label_height: f64) -> f64 {
    if container_height.is_finite() && label_height.is_finite() && label_height > 0.0 {
        ((container_height - label_height) / 2.0).max(0.0)
    } else {
        0.0
    }
}

pub(super) unsafe fn make_image(bytes: &[u8]) -> Option<Id> {
    let data = msg!(
        Id,
        (*const u8, usize),
        msg!(Id, (), class(c"NSData"), c"alloc"),
        c"initWithBytes:length:",
        bytes.as_ptr(),
        bytes.len()
    );
    let image = msg!(
        Id,
        (Id),
        msg!(Id, (), class(c"NSImage"), c"alloc"),
        c"initWithData:",
        data
    );
    msg!((), (), data, c"release");
    (!image.is_null()).then_some(image)
}

pub(super) unsafe fn color_with_white(white: f64, alpha: f64) -> Id {
    msg!(
        Id,
        (f64, f64),
        class(c"NSColor"),
        c"colorWithWhite:alpha:",
        white,
        alpha
    )
}

unsafe fn make_custom_item(identifier: Id, view: Id) -> Id {
    let allocated = msg!(Id, (), class(c"NSCustomTouchBarItem"), c"alloc");
    let item = msg!(Id, (Id), allocated, c"initWithIdentifier:", identifier);
    msg!((), (Id), item, c"setView:", view);
    item
}

unsafe fn make_button(title: &str, target: Id, action: &CStr) -> Id {
    msg!(
        Id,
        (Id, Id, objc::Sel),
        class(c"NSButton"),
        c"buttonWithTitle:target:action:",
        objc::nsstring(title),
        target,
        objc::sel(action)
    )
}

#[cfg(test)]
mod tests {
    use super::centered_label_y;

    #[test]
    fn centers_the_placeholder_line_band_in_the_cover_box() {
        assert_eq!(centered_label_y(26.0, 19.0), 3.5);
        assert_eq!(centered_label_y(26.0, 26.0), 0.0);
        assert_eq!(centered_label_y(26.0, 30.0), 0.0);
        assert_eq!(centered_label_y(26.0, 0.0), 0.0);
        assert_eq!(centered_label_y(26.0, f64::NAN), 0.0);
    }
}

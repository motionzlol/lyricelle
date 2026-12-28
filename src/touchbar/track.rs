//! Applying now-playing metadata to the Touch Bar views.

use std::ptr;

use crate::objc::{self, c_bool, class, msg};

use super::build::{color_with_white, make_image};
use super::*;

pub(super) unsafe fn apply_now_playing(state: &State, track: &Track) {
    let idle = track.title.is_empty();

    if idle {
        msg!(
            (),
            (Id),
            state.title_label,
            c"setStringValue:",
            state.idle_text
        );
    } else {
        let title = objc::nsstring(&track.title);
        msg!((), (Id), state.title_label, c"setStringValue:", title);
        msg!((), (), title, c"release");
    }

    let secondary = if idle {
        ""
    } else if !track.artist.is_empty() {
        track.artist.as_str()
    } else {
        track.album.as_str()
    };
    let secondary_string = objc::nsstring(secondary);
    msg!(
        (),
        (Id),
        state.artist_label,
        c"setStringValue:",
        secondary_string
    );
    msg!((), (), secondary_string, c"release");

    let title_color = if idle {
        color_with_white(IDLE_TEXT_WHITE, ALPHA_ONE)
    } else {
        msg!(Id, (), class(c"NSColor"), c"whiteColor")
    };
    msg!((), (Id), state.title_label, c"setTextColor:", title_color);

    let image = if !idle && !track.artwork.is_empty() {
        make_image(&track.artwork)
    } else {
        None
    };

    match image {
        Some(image) => {
            msg!((), (Id), state.artwork_view, c"setImage:", image);
            msg!((), (), image, c"release");
            msg!(
                (),
                (objc::Bool),
                state.artwork_view,
                c"setHidden:",
                c_bool(false)
            );
            msg!(
                (),
                (objc::Bool),
                state.artwork_placeholder,
                c"setHidden:",
                c_bool(true)
            );
        }
        None => {
            msg!((), (Id), state.artwork_view, c"setImage:", ptr::null_mut());
            msg!(
                (),
                (objc::Bool),
                state.artwork_view,
                c"setHidden:",
                c_bool(true)
            );
            msg!(
                (),
                (objc::Bool),
                state.artwork_placeholder,
                c"setHidden:",
                c_bool(false)
            );
        }
    }

    update_now_text_layout(state);
}

/// Sizes the title/artist labels to their text and gives the remaining width
/// between that block and the time label to the lyric area.
unsafe fn update_now_text_layout(state: &State) {
    let title_width = (measure_label_text(state.title_label, state.title_font)
        + NOW_TEXT_EXTRA_WIDTH)
        .clamp(1.0, NOW_TEXT_MAX_WIDTH);
    let artist_width = (measure_label_text(state.artist_label, state.artist_font)
        + NOW_TEXT_EXTRA_WIDTH)
        .clamp(1.0, NOW_TEXT_MAX_WIDTH);

    msg!(
        (),
        (objc::CGRect),
        state.title_label,
        c"setFrame:",
        objc::rect(NOW_TEXT_X, TITLE_TOP, title_width, TITLE_HEIGHT)
    );
    msg!(
        (),
        (objc::CGRect),
        state.artist_label,
        c"setFrame:",
        objc::rect(NOW_TEXT_X, ARTIST_BOTTOM, artist_width, ARTIST_HEIGHT)
    );

    let text_block = title_width.max(artist_width).max(20.0);
    let lyric_x = NOW_TEXT_X + text_block + LYRIC_GAP;
    let lyric_width = (LYRIC_RIGHT - lyric_x).max(160.0);
    lyrics::set_region(lyric_x, lyric_width);
}

unsafe fn measure_label_text(label: Id, font: Id) -> f64 {
    let string: Id = msg!(Id, (), label, c"stringValue");
    if string.is_null() {
        return 0.0;
    }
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
    if size.width.is_finite() && size.width > 0.0 {
        size.width
    } else {
        0.0
    }
}

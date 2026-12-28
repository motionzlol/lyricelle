//! Three-dot instrumental break: view geometry and brightness sweep.

use crate::objc::{self, msg, Id};

use super::views::set_dot_white;
use super::*;

/// Three 13 pt-spaced, 8 pt dots, like Apple Music's instrumental mark.
pub(super) const DOT_DIAMETER: f64 = 8.0;
pub(super) const DOT_SPACING: f64 = 13.0;
pub(super) const DOT_CENTER_Y: f64 = 15.0;
/// Width of the soft sweep front that brightens the dots, in dot spacings.
const DOT_FRONT_WIDTH: f64 = 0.62;

pub(super) unsafe fn render_dots(
    dots: [Id; 3],
    slot: &mut SlotRender,
    region_width: f64,
    progress: f64,
) {
    let center_x = region_width * 0.5;
    if slot.shown_dots_center.is_nan() || (slot.shown_dots_center - center_x).abs() > 0.04 {
        for (index, dot) in dots.iter().enumerate() {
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

    for (index, dot) in dots.iter().enumerate() {
        let level = dot_brightness(progress, index);
        let white = BASE_TEXT_WHITE + (BRIGHT_TEXT_WHITE - BASE_TEXT_WHITE) * level;
        if slot.dot_whites[index].is_nan() || (slot.dot_whites[index] - white).abs() > 0.003 {
            set_dot_white(*dot, white);
            slot.dot_whites[index] = white;
        }
    }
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

#[cfg(test)]
mod tests {
    use super::dot_brightness;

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

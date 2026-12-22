use proptest::prelude::*;

use super::*;

/// Every role a text is drawn in.
const TEXT_ROLES: [PaintRole; 10] = [
    PaintRole::Text,
    PaintRole::TextFocused,
    PaintRole::TextWarning,
    PaintRole::Cell,
    PaintRole::CellFocused,
    PaintRole::KeyBarEntry,
    PaintRole::KeyBarEntryGreyed,
    PaintRole::SlotEmptyText,
    PaintRole::SlotCaption,
    PaintRole::TooltipValueName,
];

const WHITE: f32 = 1.0;
const BLACK: f32 = 0.0;
/// The main pass clears to black.
const CLEAR: f32 = 0.0;

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(linear: [f32; 3]) -> f32 {
    0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
}

/// The contrast of an opaque text colour over a grey scene (sRGB value `grey`) under the dim
/// and the panel, with the layers blended in linear space or in gamma space.
fn contrast(text: [u8; 4], grey: f32, linear_blend: bool) -> f32 {
    let space = |c: f32| if linear_blend { to_linear(c) } else { c };
    let mut shown = [space(grey); 3];
    for layer in [PaintRole::Dim, PaintRole::Panel] {
        let [r, g, b, a] = default_fill(layer).to_srgba_unmultiplied();
        let alpha = f32::from(a) / 255.0;
        for (acc, c) in shown.iter_mut().zip([r, g, b]) {
            *acc = space(f32::from(c) / 255.0) * alpha + *acc * (1.0 - alpha);
        }
    }
    let background = luminance(shown.map(|c| if linear_blend { c } else { to_linear(c) }));
    let [r, g, b, _] = text;
    let foreground = luminance([r, g, b].map(|c| to_linear(f32::from(c) / 255.0)));
    let (hi, lo) = if foreground > background {
        (foreground, background)
    } else {
        (background, foreground)
    };
    (hi + 0.05) / (lo + 0.05)
}

fn assert_readable(grey: f32) -> Result<(), TestCaseError> {
    for role in TEXT_ROLES {
        for linear_blend in [true, false] {
            let ratio = contrast(role.default_color(), grey, linear_blend);
            prop_assert!(
                ratio >= 4.5,
                "{role:?} over grey {grey} (linear blend {linear_blend}) is {ratio}:1"
            );
        }
    }
    Ok(())
}

#[test]
fn every_menu_text_colour_has_at_least_4_5_to_1_over_any_background() {
    for grey in [WHITE, BLACK, CLEAR] {
        assert_readable(grey).expect("a pure white, black or clear scene stays readable");
    }
}

proptest! {
    #[test]
    fn every_menu_text_colour_is_readable_over_any_grey(grey in 0.0f32..=1.0) {
        assert_readable(grey)?;
    }
}

/// The roles a text on a selected row, cell or slot can be drawn in (a caption is drawn over a
/// selected slot). The greyed, empty, warning and tooltip roles are never on the selection fill.
const SELECTABLE_TEXT_ROLES: [PaintRole; 7] = [
    PaintRole::Text,
    PaintRole::TextFocused,
    PaintRole::Cell,
    PaintRole::CellFocused,
    PaintRole::Slot,
    PaintRole::SlotFocused,
    PaintRole::SlotCaption,
];

/// The contrast of an opaque text colour over a grey scene under the dim, the panel and the
/// selection fill.
fn contrast_over_selection(text: [u8; 4], grey: f32, linear_blend: bool) -> f32 {
    let space = |c: f32| if linear_blend { to_linear(c) } else { c };
    let mut shown = [space(grey); 3];
    for layer in [PaintRole::Dim, PaintRole::Panel, PaintRole::Selection] {
        let [r, g, b, a] = default_fill(layer).to_srgba_unmultiplied();
        let alpha = f32::from(a) / 255.0;
        for (acc, c) in shown.iter_mut().zip([r, g, b]) {
            *acc = space(f32::from(c) / 255.0) * alpha + *acc * (1.0 - alpha);
        }
    }
    let background = luminance(shown.map(|c| if linear_blend { c } else { to_linear(c) }));
    let [r, g, b, _] = text;
    let foreground = luminance([r, g, b].map(|c| to_linear(f32::from(c) / 255.0)));
    let (hi, lo) = if foreground > background {
        (foreground, background)
    } else {
        (background, foreground)
    };
    (hi + 0.05) / (lo + 0.05)
}

proptest! {
    #[test]
    fn every_text_role_passes_contrast_over_the_selection_fill(grey in 0.0f32..=1.0) {
        // Roles of things that cannot be selected are not on the fill.
        for role in SELECTABLE_TEXT_ROLES {
            for linear_blend in [true, false] {
                let ratio = contrast_over_selection(role.default_color(), grey, linear_blend);
                prop_assert!(
                    ratio >= 4.5,
                    "{role:?} over the selection over grey {grey} (linear blend {linear_blend}) is {ratio}:1"
                );
            }
        }
    }
}

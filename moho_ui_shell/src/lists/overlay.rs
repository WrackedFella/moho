//! The layout of an item's overlay inside its cell: the name at the top, the words at the foot and
//! the icon between them.

use super::Overlay;
use crate::menu::Rect;

/// Font size of the name an overlaid cell shows, in points.
pub(crate) const NAME_SIZE: f32 = 12.0;
/// Font size of an overlay's words, in points.
pub(crate) const WORDS_SIZE: f32 = 10.0;
/// The largest side of an overlay's icon, in points.
pub(crate) const ICON_MAX: f32 = 40.0;
/// The room an icon needs to be drawn at all, in points.
pub(crate) const ICON_MIN: f32 = 8.0;
/// Space between the cell's edge and the text, in points.
const PAD: f32 = 3.0;
/// Space between the icon and the name or the words, in points.
const GAP: f32 = 2.0;
const ELLIPSIS: &str = "…";

/// One line of text laid out: the text as drawn, after any cut with an ellipsis, and the rect it
/// takes, as wide as `measure` says the text is and as tall as its font size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Line {
    pub text: String,
    pub rect: Rect,
}

/// Where the parts of an overlay sit in a cell.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OverlayLayout {
    /// The item's name, one line at the top, at [`NAME_SIZE`].
    pub name: Line,
    /// The words, centred at the foot on one or two lines, at [`WORDS_SIZE`].
    pub words: Vec<Line>,
    /// The icon's square; `None` when there is no icon to draw or no room for one.
    pub icon: Option<Rect>,
}

/// `text` if it is at most `room` wide, else its longest start that fits with an ellipsis.
fn cut(text: &str, size: f32, room: f32, measure: &dyn Fn(&str, f32) -> f32) -> String {
    if measure(text, size) <= room {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    (0..chars.len())
        .rev()
        .map(|kept| {
            let start: String = chars[..kept].iter().collect();
            format!("{}{ELLIPSIS}", start.trim_end())
        })
        .find(|candidate| measure(candidate, size) <= room)
        .unwrap_or_else(|| ELLIPSIS.to_owned())
}

/// The words on one or two lines at most `room` wide: the first breaks at a space, and what two
/// lines cannot hold is cut with an ellipsis.
fn wrap(text: &str, room: f32, measure: &dyn Fn(&str, f32) -> f32) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Vec::new();
    };
    if measure(first, WORDS_SIZE) > room {
        return vec![cut(&words.join(" "), WORDS_SIZE, room, measure)];
    }
    let mut taken = 1;
    while taken < words.len() && measure(&words[..=taken].join(" "), WORDS_SIZE) <= room {
        taken += 1;
    }
    let mut lines = vec![words[..taken].join(" ")];
    if taken < words.len() {
        lines.push(cut(&words[taken..].join(" "), WORDS_SIZE, room, measure));
    }
    lines
}

/// What a cell too small for its name and words shows: nothing, as an empty line at its corner.
fn nothing(rect: Rect) -> OverlayLayout {
    OverlayLayout {
        name: Line {
            text: String::new(),
            rect: Rect {
                min: rect.min,
                max: rect.min,
            },
        },
        words: Vec::new(),
        icon: None,
    }
}

/// Lays out `overlay` and the item's `name` in the cell `rect`; `measure` is the width of a line
/// of text at a font size.
pub(crate) fn layout(
    rect: Rect,
    name: &str,
    overlay: &Overlay,
    measure: &dyn Fn(&str, f32) -> f32,
) -> OverlayLayout {
    let room = rect.max[0] - rect.min[0] - 2.0 * PAD;
    let height = rect.max[1] - rect.min[1];
    if room <= 0.0 || height < 2.0 * PAD + NAME_SIZE {
        return nothing(rect);
    }
    let middle = f32::midpoint(rect.min[0], rect.max[0]);
    let line = |text: String, top: f32, size: f32| {
        let half = measure(&text, size) / 2.0;
        Line {
            rect: Rect {
                min: [middle - half, top],
                max: [middle + half, top + size],
            },
            text,
        }
    };
    let name = line(
        cut(name, NAME_SIZE, room, measure),
        rect.min[1] + PAD,
        NAME_SIZE,
    );
    let texts = wrap(&overlay.text, room, measure);
    let block = WORDS_SIZE * texts.len() as f32;
    if height < 2.0 * PAD + NAME_SIZE + block {
        return nothing(rect);
    }
    let foot = rect.max[1] - PAD;
    let icon = overlay.icon.and_then(|_| {
        let top = name.rect.max[1] + GAP;
        let bottom = foot - block - if texts.is_empty() { 0.0 } else { GAP };
        let side = ICON_MAX.min(bottom - top).min(room);
        (side >= ICON_MIN).then(|| {
            let centre = f32::midpoint(top, bottom);
            Rect {
                min: [middle - side / 2.0, centre - side / 2.0],
                max: [middle + side / 2.0, centre + side / 2.0],
            }
        })
    });
    let words_top = if icon.is_some() {
        foot - block
    } else {
        let under = name.rect.max[1];
        (under + (foot - under - block) / 2.0).max(under)
    };
    let words = texts
        .into_iter()
        .enumerate()
        .map(|(at, text)| line(text, words_top + WORDS_SIZE * at as f32, WORDS_SIZE))
        .collect();
    OverlayLayout { name, words, icon }
}

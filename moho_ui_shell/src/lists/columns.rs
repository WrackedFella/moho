//! Which part of a framed screen goes where: the columns' parts, a column's width, and the areas
//! its parts stack into. Pure functions over plain data.

use super::grid::{CARD_WIDTH, TITLE_SPACE};
use super::{Area, Column, ColumnPart, Header, ListId, OpenLists, Rect, rect_of};

/// Space between two parts of a column, in points.
pub(super) const PART_GAP: f32 = 12.0;

/// One part of a drawn column.
#[derive(Clone, Copy, Debug)]
pub(super) enum Part<'a> {
    /// The list at this index of the screen's lists.
    List(usize),
    /// The Details card under this header.
    Card(&'a Header),
}

impl<A> OpenLists<A> {
    /// The columns the screen draws, left to right, each with its parts top to bottom; see
    /// [`arrange`]. A screen with no frame has a column for each list.
    pub(super) fn arranged(&self) -> Vec<Vec<Part<'_>>> {
        let ids: Vec<ListId> = self.data.lists.iter().map(|list| list.id).collect();
        let named = self.data.frame.as_ref().map_or(&[][..], |f| &f.columns);
        arrange(named, &ids)
    }

    /// Whether each list is covered, in list order: it shares a column with the Details card
    /// while the pin is drawn in the card. For callers with no [`Columns`](super::Columns) in
    /// hand; ask once, not per list.
    pub(super) fn covered_lists(&self) -> Vec<bool> {
        let mut covered = vec![false; self.data.lists.len()];
        if self.pin_in_card().is_none() {
            return covered;
        }
        for parts in self.arranged() {
            if parts.iter().any(|part| matches!(part, Part::Card(_))) {
                for part in &parts {
                    if let Part::List(at) = part {
                        covered[*at] = true;
                    }
                }
            }
        }
        covered
    }
}

/// Where the cards of a column holding an expanded pin go.
#[derive(Clone, Copy, Debug)]
pub(super) struct Expanded {
    /// The card header's band, at the column's top.
    pub title: Rect,
    /// The pin's body, under the header.
    pub pin: Rect,
    /// The focused row's short card, at the column's foot.
    pub short: Option<Rect>,
    /// The rule between the pin and the short card.
    pub rule: Option<Rect>,
}

/// The expanded card of `column` under a header `header` points tall, and the short card at its
/// foot when `short` (the height its lines ask for) is `Some`: as tall as its lines, up to half
/// the body, with [`PART_GAP`] and a rule between the two.
pub(super) fn expand(column: Rect, header: f32, short: Option<f32>) -> Expanded {
    let whole = stack(column, &[Extent { header, own: None }])[0];
    let body = whole.body;
    let wanted = short
        .map(|lines| lines.min((body.max[1] - body.min[1]) / 2.0))
        .filter(|height| *height > 0.0);
    let Some(height) = wanted else {
        return Expanded {
            title: whole.title,
            pin: body,
            short: None,
            rule: None,
        };
    };
    let top = body.max[1] - height;
    let gap = top - PART_GAP;
    let rule_y = top - PART_GAP / 2.0;
    Expanded {
        title: whole.title,
        pin: rect_of(body.min, [body.max[0], gap.max(body.min[1])]),
        short: Some(rect_of([body.min[0], top], body.max)),
        rule: Some(rect_of(
            [body.min[0], rule_y - 0.5],
            [body.max[0], rule_y + 0.5],
        )),
    }
}

/// The columns to draw, left to right, each with its parts top to bottom.
///
/// With no `columns`, every list has a column of its own, in list order. Otherwise a part naming
/// a list not in `ids` is skipped, a list named twice is kept at its first place, only the first
/// Details card is kept, a column left with no part is dropped, and each list no column names
/// gets a column of its own after the others, in list order.
fn arrange<'a>(columns: &'a [Column], ids: &[ListId]) -> Vec<Vec<Part<'a>>> {
    let mut named = vec![false; ids.len()];
    let mut card = false;
    let mut drawn: Vec<Vec<Part<'a>>> = Vec::new();
    for column in columns {
        let mut parts = Vec::new();
        for part in &column.parts {
            match part {
                ColumnPart::List(id) => {
                    if let Some(at) = ids.iter().position(|other| other == id)
                        && !named[at]
                    {
                        named[at] = true;
                        parts.push(Part::List(at));
                    }
                }
                ColumnPart::Details(header) => {
                    if !card {
                        card = true;
                        parts.push(Part::Card(header));
                    }
                }
            }
        }
        if !parts.is_empty() {
            drawn.push(parts);
        }
    }
    drawn.extend(
        named
            .iter()
            .enumerate()
            .filter(|(_, named)| !**named)
            .map(|(at, _)| vec![Part::List(at)]),
    );
    drawn
}

/// What a column needs across: the width of its widest rows list (0 with none), the most cells
/// across any of its grids and panels, and whether it holds the card.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Need {
    pub fixed: f32,
    pub cells: u32,
    pub card: bool,
}

impl Need {
    /// The column's width at `pitch` points a cell: its widest part, and at least the card's.
    pub(super) fn width(&self, pitch: f32) -> f32 {
        let card = if self.card { CARD_WIDTH } else { 0.0 };
        self.fixed.max(self.cells as f32 * pitch).max(card)
    }
}

/// The height one part asks for: its header's line, and a body of its own when it has a fixed
/// one.
#[derive(Clone, Copy, Debug)]
pub(super) struct Extent {
    /// The header's height; 0 when there is none.
    pub header: f32,
    /// The body's height when it cannot scroll; `None` shares what is left.
    pub own: Option<f32>,
}

/// The height of a header and the space under it, or 0 with no header.
fn header_block(header: f32) -> f32 {
    if header > 0.0 {
        header + TITLE_SPACE
    } else {
        0.0
    }
}

/// The area of each of `parts` stacked top to bottom in `column`, [`PART_GAP`] apart. Parts with
/// a body of their own take it; the others share what is left equally, headers included. When
/// every part has a body of its own the last one takes what is left too.
pub(super) fn stack(column: Rect, parts: &[Extent]) -> Vec<Area> {
    let count = parts.len();
    let own_of = |at: usize, part: &Extent| {
        part.own
            .filter(|_| at + 1 < count || parts.iter().any(|other| other.own.is_none()))
    };
    let taken: f32 = parts
        .iter()
        .enumerate()
        .filter_map(|(at, part)| own_of(at, part).map(|own| header_block(part.header) + own))
        .sum();
    let sharing = (0..count)
        .filter(|at| own_of(*at, &parts[*at]).is_none())
        .count();
    let gaps = PART_GAP * count.saturating_sub(1) as f32;
    let left = (column.max[1] - column.min[1] - gaps - taken).max(0.0);
    let share = left / sharing.max(1) as f32;
    let (min_x, max_x) = (column.min[0], column.max[0]);
    let mut top = column.min[1];
    parts
        .iter()
        .enumerate()
        .map(|(at, part)| {
            let own = own_of(at, part);
            let end = match own {
                Some(own) => top + header_block(part.header) + own,
                None if at + 1 == count => column.max[1],
                None => top + share,
            };
            let body_top = top + header_block(part.header);
            let area = Area {
                title: rect_of([min_x, top], [max_x, top + part.header]),
                body: rect_of([min_x, body_top], [max_x, end.max(body_top)]),
            };
            top = end + PART_GAP;
            area
        })
        .collect()
}

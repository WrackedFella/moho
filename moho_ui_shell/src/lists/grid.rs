//! Grid geometry as pure functions over plain numbers: how big a cell is, where each list's
//! column starts, and which item lies nearest in a direction.

use super::{GridCell, ListLayout};

/// The smallest cell pitch, in points.
pub(crate) const MIN_PITCH: f32 = 36.0;
/// The largest cell pitch, in points.
pub(crate) const MAX_PITCH: f32 = 48.0;

/// An arrow key's direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The one cell pitch of a screen of lists `layouts` in a window `window_width` points across: as
/// large as fits, a whole number of points within [`MIN_PITCH`] and [`MAX_PITCH`].
pub(crate) fn pitch(window_width: f32, layouts: &[ListLayout]) -> f32 {
    let _ = (window_width, layouts);
    MAX_PITCH
}

/// The left edge of each list's column on a screen of `layouts` in a window `window_width` points
/// across, with cells `pitch` points wide: centred, rows lists 320 wide, 64 apart.
pub(crate) fn column_lefts(window_width: f32, layouts: &[ListLayout], pitch: f32) -> Vec<f32> {
    let _ = (window_width, pitch);
    vec![0.0; layouts.len()]
}

/// The item of `cells` that lies nearest `from` in `direction`, as an index into `cells`; `None`
/// when nothing lies that way. A `None` cell is not shown and never qualifies.
pub(crate) fn nearest(
    cells: &[Option<GridCell>],
    from: usize,
    direction: Direction,
) -> Option<usize> {
    let _ = (cells, from, direction);
    None
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{Just, Strategy, prop, prop_assert, prop_oneof, proptest};

    use super::*;
    use crate::lists::GridPos;

    const LIST_WIDTH: f32 = 320.0;
    const GAP: f32 = 64.0;

    fn grid(width: u16) -> ListLayout {
        ListLayout::Grid { width }
    }

    /// The width of a list's column, in points, with cells `pitch` wide.
    fn column_width(layout: ListLayout, pitch: f32) -> f32 {
        match layout {
            ListLayout::Rows => LIST_WIDTH,
            ListLayout::Grid { width } => f32::from(width.max(1)) * pitch,
        }
    }

    fn cell(column: u16, row: u16, width: u16, height: u16) -> Option<GridCell> {
        Some(GridCell {
            at: GridPos { column, row },
            width,
            height,
        })
    }

    #[test]
    fn three_grids_of_twenty_columns_beside_a_rows_list_fit_1280_and_1920() {
        let layouts = [grid(8), grid(5), grid(7), ListLayout::Rows];

        for (window, expected_pitch) in [(1280.0_f32, 38.0_f32), (1920.0, 48.0)] {
            let pitch = pitch(window, &layouts);
            let lefts = column_lefts(window, &layouts, pitch);

            assert_eq!(pitch, expected_pitch, "pitch in a {window} window");
            assert_eq!(lefts.len(), layouts.len());
            assert!(lefts[0] >= 0.0, "first column at {} in {window}", lefts[0]);
            let last = layouts.len() - 1;
            assert!(
                lefts[last] + column_width(layouts[last], pitch) <= window,
                "last column ends past the window {window}: {lefts:?}"
            );
            for at in 1..layouts.len() {
                let before_ends = lefts[at - 1] + column_width(layouts[at - 1], pitch);
                assert_eq!(
                    lefts[at],
                    before_ends + GAP,
                    "column {at} sits one gap after column {} in {window}",
                    at - 1
                );
            }
            let total: f32 = layouts.iter().map(|l| column_width(*l, pitch)).sum::<f32>()
                + GAP * (layouts.len() - 1) as f32;
            assert_eq!(lefts[0], window / 2.0 - total / 2.0, "centred in {window}");
        }
    }

    fn layout_strategy() -> impl Strategy<Value = ListLayout> {
        prop_oneof![Just(ListLayout::Rows), (0u16..=30).prop_map(grid)]
    }

    proptest! {
        #[test]
        fn pitch_stays_within_its_floor_and_ceiling_and_fits_when_above_the_floor(
            layouts in prop::collection::vec(layout_strategy(), 1..=6),
            window in 320.0f32..=3840.0,
        ) {
            let pitch = pitch(window, &layouts);

            prop_assert!((MIN_PITCH..=MAX_PITCH).contains(&pitch), "pitch {pitch}");
            prop_assert!(pitch == pitch.floor(), "pitch {pitch} is not a whole number");
            let rows = layouts.iter().filter(|l| **l == ListLayout::Rows).count();
            let columns: u32 = layouts
                .iter()
                .map(|l| match l {
                    ListLayout::Rows => 0,
                    ListLayout::Grid { width } => u32::from((*width).max(1)),
                })
                .sum();
            let available = window - LIST_WIDTH * rows as f32 - GAP * (layouts.len() - 1) as f32;
            if columns > 0 && available >= MIN_PITCH * columns as f32 {
                prop_assert!(
                    pitch * columns as f32 <= available,
                    "{columns} columns of {pitch} overflow {available}"
                );
            }
            if columns > 0 && available >= MAX_PITCH * columns as f32 {
                prop_assert!(pitch == MAX_PITCH, "room for {MAX_PITCH} but pitch {pitch}");
            }
        }
    }

    #[test]
    fn nearest_item_is_deterministic() {
        let from = cell(3, 3, 1, 1);
        let first_above = cell(5, 2, 1, 1);
        let first_below = cell(5, 4, 1, 1);
        let one_gap_nearer = cell(4, 3, 1, 1);
        let beyond = cell(8, 3, 1, 1);
        let hidden = None;
        let up_then_down = [from.clone(), first_above.clone(), first_below.clone()];
        let down_then_up = [from.clone(), first_below, first_above];
        let with_nearer = [from, beyond, hidden, one_gap_nearer];

        let tie_up_first = nearest(&up_then_down, 0, Direction::Right);
        let tie_down_first = nearest(&down_then_up, 0, Direction::Right);
        let again = nearest(&up_then_down, 0, Direction::Right);
        let by_gap = nearest(&with_nearer, 0, Direction::Right);
        let nothing_left = nearest(&with_nearer, 0, Direction::Left);
        let hidden_is_skipped = nearest(&with_nearer, 2, Direction::Right);

        assert_eq!(
            tie_up_first,
            Some(1),
            "equal gap and distance: the earlier row"
        );
        assert_eq!(
            tie_down_first,
            Some(1),
            "equal gap and distance: the earlier row"
        );
        assert_eq!(again, tie_up_first, "the same input gives the same answer");
        assert_eq!(by_gap, Some(3), "the smaller gap wins");
        assert_eq!(nothing_left, None);
        assert_eq!(
            hidden_is_skipped, None,
            "a row with no cell is not a source"
        );
    }
}

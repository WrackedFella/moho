//! Grid geometry for item lists: pure functions over plain numbers, no egui.

use super::{GridCell, LIST_GAP, LIST_WIDTH};

/// The smallest and largest side of one grid cell, in points.
pub(super) const MIN_PITCH: f32 = 36.0;
pub(super) const MAX_PITCH: f32 = 48.0;

/// A direction an arrow key moves focus in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The side of one grid cell on a window `window_width` points across, shared by every grid:
/// the width left after `row_lists` rows lists of 320 points and `gaps` gaps of 64 points, shared
/// among `columns` grid columns, rounded down and kept within [`MIN_PITCH`] and [`MAX_PITCH`].
pub(super) fn pitch(window_width: f32, row_lists: usize, gaps: usize, columns: u32) -> f32 {
    let free = window_width - LIST_WIDTH * row_lists as f32 - LIST_GAP * gaps as f32;
    (free / columns.max(1) as f32)
        .floor()
        .clamp(MIN_PITCH, MAX_PITCH)
}

/// The left edge of each of the columns `widths` points wide, side by side with 64-point gaps
/// and centred on a window `window_width` points across.
pub(super) fn column_lefts(window_width: f32, widths: &[f32]) -> Vec<f32> {
    let total = widths.iter().sum::<f32>() + LIST_GAP * widths.len().saturating_sub(1) as f32;
    let mut left = window_width / 2.0 - total / 2.0;
    widths
        .iter()
        .map(|width| {
            let this = left;
            left += width + LIST_GAP;
            this
        })
        .collect()
}

/// The height in cells of a grid holding `cells`: the lowest item's bottom and one spare row;
/// an empty grid has one row. A size of 0 lays out as 1.
pub(super) fn rows<'a>(cells: impl Iterator<Item = &'a GridCell>) -> u32 {
    cells
        .map(|cell| u32::from(cell.at.row) + u32::from(cell.height.max(1)))
        .max()
        .unwrap_or(0)
        + 1
}

/// The item of `cells` nearest to the one at `from` in `direction`, among the items whose box
/// starts beyond the edge of the `from` box that way; `None` when there is none. Nearest is by gap
/// along the arrow, then by distance between centres across it, then by order in `cells`. An entry
/// of `None` is not shown and is never chosen.
pub(super) fn nearest(
    cells: &[Option<GridCell>],
    from: usize,
    direction: Direction,
) -> Option<usize> {
    let source = cells.get(from)?.as_ref()?;
    let (left, top) = (u32::from(source.at.column), u32::from(source.at.row));
    let (right, bottom) = (
        left + u32::from(source.width.max(1)),
        top + u32::from(source.height.max(1)),
    );
    // Twice the centre, to stay in whole numbers.
    let centre = |cell: &GridCell| {
        (
            2 * u32::from(cell.at.column) + u32::from(cell.width.max(1)),
            2 * u32::from(cell.at.row) + u32::from(cell.height.max(1)),
        )
    };
    let (source_x, source_y) = centre(source);
    cells
        .iter()
        .enumerate()
        .filter(|(at, _)| *at != from)
        .filter_map(|(at, cell)| {
            let cell = cell.as_ref()?;
            let (start_x, start_y) = (u32::from(cell.at.column), u32::from(cell.at.row));
            let (end_x, end_y) = (
                start_x + u32::from(cell.width.max(1)),
                start_y + u32::from(cell.height.max(1)),
            );
            let (cell_x, cell_y) = centre(cell);
            let (gap, across) = match direction {
                Direction::Right => (start_x.checked_sub(right)?, cell_y.abs_diff(source_y)),
                Direction::Left => (left.checked_sub(end_x)?, cell_y.abs_diff(source_y)),
                Direction::Down => (start_y.checked_sub(bottom)?, cell_x.abs_diff(source_x)),
                Direction::Up => (top.checked_sub(end_y)?, cell_x.abs_diff(source_x)),
            };
            Some((gap, across, at))
        })
        .min()
        .map(|(_, _, at)| at)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{prop_assert, prop_assert_eq, proptest};

    use super::*;
    use crate::lists::GridPos;

    fn cell(column: u16, row: u16, width: u16, height: u16) -> Option<GridCell> {
        Some(GridCell {
            at: GridPos { column, row },
            width,
            height,
        })
    }

    #[test]
    fn three_grids_of_twenty_columns_beside_a_rows_list_fit_1280_and_1920() {
        for (window, expected_pitch) in [(1280.0_f32, 38.0_f32), (1920.0, 48.0)] {
            // Inventory 8, breakdown 4 and crate 8 columns, then the magazine slot rows list.
            let side = pitch(window, 1, 3, 20);
            let widths = [8.0 * side, 4.0 * side, 8.0 * side, 320.0];

            let lefts = column_lefts(window, &widths);

            assert_eq!(side, expected_pitch, "pitch at {window}");
            assert_eq!(lefts.len(), 4, "one left edge per column at {window}");
            assert!(lefts[0] >= 0.0, "the first box starts inside at {window}");
            let right_edge = lefts[3] + widths[3];
            assert!(
                right_edge <= window,
                "the last box ends at {right_edge}, past the window {window}"
            );
            for at in 0..3 {
                assert_eq!(
                    lefts[at + 1] - (lefts[at] + widths[at]),
                    64.0,
                    "columns {at} and {} are one 64-point gap apart at {window}",
                    at + 1
                );
            }
            assert_eq!(
                lefts[0],
                window - right_edge,
                "the columns are centred at {window}"
            );
        }
    }

    proptest! {
        #[test]
        fn pitch_stays_within_its_floor_and_ceiling_and_fits_when_above_the_floor(
            window in 320_u32..4000,
            row_lists in 0_usize..4,
            grid_lists in 1_usize..4,
            columns in 4_u32..80,
        ) {
            let window = window as f32;
            let gaps = row_lists + grid_lists - 1;
            let available = window - 320.0 * row_lists as f32 - 64.0 * gaps as f32;

            let side = pitch(window, row_lists, gaps, columns);

            prop_assert!((MIN_PITCH..=MAX_PITCH).contains(&side), "pitch {side}");
            prop_assert_eq!(side, side.floor(), "a whole number of points");
            if available >= MIN_PITCH * columns as f32 {
                prop_assert!(
                    side * columns as f32 <= available,
                    "{columns} columns of {side} overflow {available}"
                );
                if side < MAX_PITCH {
                    prop_assert!(
                        (side + 1.0) * columns as f32 > available,
                        "{side} is not the largest that fits {available} over {columns} columns"
                    );
                }
            } else {
                prop_assert_eq!(side, MIN_PITCH, "a screen past the budget keeps the floor");
            }
        }
    }

    #[test]
    fn nearest_item_is_deterministic() {
        // Cell 0 is the focused box: columns 0..2, rows 0..2, centre (1, 1).
        let cells = vec![
            cell(0, 0, 2, 2),
            cell(2, 1, 1, 1),
            cell(2, 0, 1, 1),
            None,
            cell(1, 0, 1, 1),
            cell(2, 5, 1, 1),
            cell(4, 0, 1, 1),
        ];
        let mut swapped = cells.clone();
        swapped.swap(1, 2);

        let right = nearest(&cells, 0, Direction::Right);
        let right_swapped = nearest(&swapped, 0, Direction::Right);
        let down = nearest(&cells, 0, Direction::Down);
        let up = nearest(&cells, 0, Direction::Up);
        let left = nearest(&cells, 0, Direction::Left);
        let left_of_the_far_one = nearest(&cells, 6, Direction::Left);
        let again = nearest(&cells, 0, Direction::Right);

        assert_eq!(
            right,
            Some(1),
            "equal gap and equal distance across: the earlier row wins; a cell starting inside \
             the box's edge and a hidden row are not chosen"
        );
        assert_eq!(
            right_swapped,
            Some(1),
            "the tie goes to the earlier row, whichever box that is"
        );
        assert_eq!(down, Some(5), "only one box starts below the focused box");
        assert_eq!(up, None, "nothing above");
        assert_eq!(left, None, "nothing to the left");
        assert_eq!(
            left_of_the_far_one,
            Some(2),
            "gap first (three boxes are one cell away), then the one level with the centre"
        );
        assert_eq!(again, right, "the same input gives the same answer");
    }

    #[test]
    fn nearest_prefers_a_smaller_gap_over_a_closer_centre() {
        let cells = vec![cell(0, 0, 1, 1), cell(1, 6, 1, 1), cell(3, 0, 1, 1)];

        let right = nearest(&cells, 0, Direction::Right);

        assert_eq!(
            right,
            Some(1),
            "a gap of 0 beats a gap of 2, however far across"
        );
    }
}

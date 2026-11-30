//! The geometry of slots panels: pure functions over cells, no egui. Sizes are in cells.

use super::{GridCell, grid};

/// The size in cells of a panel holding `cells`: the largest `at + size` on each axis, at least
/// 1 by 1. A size of 0 counts as 1.
pub(crate) fn extent<'a>(cells: impl IntoIterator<Item = &'a GridCell>) -> (u32, u32) {
    let (columns, rows) = cells
        .into_iter()
        .map(|cell| {
            let (width, height) = grid::size_of(cell);
            (
                u32::from(cell.at.column) + width,
                u32::from(cell.at.row) + height,
            )
        })
        .fold((0, 0), |(columns, rows), (right, bottom)| {
            (columns.max(right), rows.max(bottom))
        });
    (columns.max(1), rows.max(1))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{Strategy, prop, prop_assert, prop_assert_eq, proptest};

    use super::*;
    use crate::lists::GridPos;

    fn cell(column: u16, row: u16, width: u16, height: u16) -> GridCell {
        GridCell {
            at: GridPos { column, row },
            width,
            height,
        }
    }

    fn cells() -> impl Strategy<Value = Vec<GridCell>> {
        prop::collection::vec(
            (0u16..40, 0u16..40, 0u16..8, 0u16..8)
                .prop_map(|(column, row, width, height)| cell(column, row, width, height)),
            0..12,
        )
    }

    proptest! {
        #[test]
        fn extent_is_the_largest_place_plus_size(placed in cells()) {
            let (columns, rows) = extent(&placed);

            for slot in &placed {
                let right = u32::from(slot.at.column) + u32::from(slot.width.max(1));
                let bottom = u32::from(slot.at.row) + u32::from(slot.height.max(1));
                prop_assert!(right <= columns, "{slot:?} past {columns} columns");
                prop_assert!(bottom <= rows, "{slot:?} past {rows} rows");
            }
            let widest = placed
                .iter()
                .map(|slot| u32::from(slot.at.column) + u32::from(slot.width.max(1)))
                .max()
                .unwrap_or(0);
            let tallest = placed
                .iter()
                .map(|slot| u32::from(slot.at.row) + u32::from(slot.height.max(1)))
                .max()
                .unwrap_or(0);
            prop_assert_eq!((columns, rows), (widest.max(1), tallest.max(1)));
        }
    }

    #[test]
    fn extent_of_a_gear_panel_is_its_far_edges_and_an_empty_panel_is_one_by_one() {
        let gear = [cell(0, 0, 1, 2), cell(1, 0, 2, 2), cell(3, 1, 1, 1)];
        let zero_sized = [cell(2, 3, 0, 0)];
        let none: [GridCell; 0] = [];

        assert_eq!(extent(&gear), (4, 2));
        assert_eq!(extent(&zero_sized), (3, 4), "a size of 0 counts as 1");
        assert_eq!(extent(&none), (1, 1));
    }
}

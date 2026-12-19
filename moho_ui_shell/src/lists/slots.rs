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

/// The index of the slot under `point`, measured in cells from the panel's top left: the last of
/// the boxes holding it, the one drawn on top. Edges are outside. A size of 0 counts as 1.
pub(crate) fn slot_under<'a>(
    cells: impl Iterator<Item = &'a GridCell>,
    point: [f32; 2],
) -> Option<usize> {
    cells
        .enumerate()
        .filter(|(_, cell)| {
            let (width, height) = grid::size_of(cell);
            let (left, top) = (f32::from(cell.at.column), f32::from(cell.at.row));
            point[0] > left
                && point[0] < left + width as f32
                && point[1] > top
                && point[1] < top + height as f32
        })
        .map(|(at, _)| at)
        .last()
}

/// The index, among `cells`, of the slot nearest the one at `focus` in `direction`, as
/// [`grid::nearest`] picks it among the others; `None` when `focus` is out of range or nothing
/// lies that way.
pub(crate) fn nearest<'a>(
    cells: impl Iterator<Item = &'a GridCell> + Clone,
    focus: usize,
    direction: grid::Direction,
) -> Option<usize> {
    let from = cells.clone().nth(focus)?;
    let others = cells
        .enumerate()
        .filter(|(at, _)| *at != focus)
        .map(|(_, cell)| cell);
    let found = grid::nearest(from, others, direction)?;
    // `found` counts the slots but the focused one.
    Some(found + usize::from(found >= focus))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{Strategy, prop, prop_assert, prop_assert_eq, proptest};

    use super::*;
    use crate::lists::{Caption, GridPos, ListLayout, PanelPart, SlotId, SlotPlace};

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

    #[test]
    fn a_caption_above_the_top_slot_counts_in_the_extent() {
        let slot_parts = vec![
            PanelPart::Slot(SlotPlace {
                id: SlotId(1),
                cell: cell(0, 1, 1, 1),
                empty: String::new(),
            }),
            PanelPart::Slot(SlotPlace {
                id: SlotId(2),
                cell: cell(1, 1, 1, 1),
                empty: String::new(),
            }),
        ];
        let mut captioned = slot_parts.clone();
        captioned.insert(
            0,
            PanelPart::Caption(Caption {
                text: "Magazines".to_owned(),
                cell: cell(0, 0, 3, 2),
            }),
        );
        let panel = |parts: Vec<PanelPart>| ListLayout::Slots { parts };

        assert_eq!(panel(slot_parts).panel_size(), Some((2, 2)));
        assert_eq!(
            panel(captioned).panel_size(),
            Some((3, 2)),
            "the caption widens the panel past its slots"
        );
    }

    #[test]
    fn a_caption_below_the_last_slot_counts_in_the_height_of_the_extent() {
        let parts = vec![
            PanelPart::Caption(Caption {
                text: "Magazines".to_owned(),
                cell: cell(0, 0, 2, 1),
            }),
            PanelPart::Slot(SlotPlace {
                id: SlotId(1),
                cell: cell(0, 1, 2, 1),
                empty: String::new(),
            }),
            PanelPart::Caption(Caption {
                text: "Spare".to_owned(),
                cell: cell(0, 2, 1, 2),
            }),
        ];

        assert_eq!(ListLayout::Slots { parts }.panel_size(), Some((2, 4)));
    }

    #[test]
    fn slot_under_finds_the_box_holding_the_point_and_the_last_of_overlapping_ones() {
        let panel = [cell(0, 0, 1, 2), cell(1, 0, 2, 2), cell(2, 1, 2, 1)];

        assert_eq!(slot_under(panel.iter(), [0.5, 1.5]), Some(0));
        assert_eq!(slot_under(panel.iter(), [1.5, 0.5]), Some(1));
        assert_eq!(
            slot_under(panel.iter(), [2.5, 1.5]),
            Some(2),
            "the later box is on top where two overlap"
        );
        assert_eq!(slot_under(panel.iter(), [3.5, 0.5]), None);
        assert_eq!(slot_under(panel.iter(), [-0.5, 0.5]), None);
    }

    #[test]
    fn slot_under_counts_edges_as_outside_and_a_size_of_0_as_1() {
        let panel = [cell(1, 1, 0, 0)];

        assert_eq!(slot_under(panel.iter(), [1.5, 1.5]), Some(0));
        for edge in [[1.0, 1.5], [2.0, 1.5], [1.5, 1.0], [1.5, 2.0]] {
            assert_eq!(slot_under(panel.iter(), edge), None, "{edge:?}");
        }
    }

    #[test]
    fn nearest_shifts_the_index_back_over_the_skipped_focus() {
        // 0 | 1 | 2 in a row: a step right from 0 finds 1 (before the shift 0), from 1 finds 2.
        let row = [cell(0, 0, 1, 1), cell(1, 0, 1, 1), cell(2, 0, 1, 1)];

        assert_eq!(nearest(row.iter(), 0, grid::Direction::Right), Some(1));
        assert_eq!(nearest(row.iter(), 1, grid::Direction::Right), Some(2));
        assert_eq!(nearest(row.iter(), 2, grid::Direction::Left), Some(1));
        assert_eq!(nearest(row.iter(), 1, grid::Direction::Left), Some(0));
    }

    #[test]
    fn nearest_is_none_with_nothing_that_way_or_a_focus_out_of_range() {
        let row = [cell(0, 0, 1, 1), cell(1, 0, 1, 1)];

        assert_eq!(nearest(row.iter(), 0, grid::Direction::Left), None);
        assert_eq!(nearest(row.iter(), 1, grid::Direction::Down), None);
        assert_eq!(nearest(row.iter(), 2, grid::Direction::Right), None);
    }
}

//! The arrangement of an inventory grid: every item placed biggest first, first fit.

use crate::item::{ItemClass, Size};

/// What [`arrange`] reads of one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridItem {
    pub size: Size,
    pub class: ItemClass,
    pub name: String,
}

/// Where [`arrange`] puts the item at `index` of its input: its top-left cell, counted from the
/// top left of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    pub index: usize,
    pub column: u16,
    pub row: u16,
}

/// The rank of `class` in the arrangement: weapons first, then gear, consumables and tools.
const fn class_rank(class: ItemClass) -> u8 {
    match class {
        ItemClass::Weapon => 0,
        ItemClass::Gear => 1,
        ItemClass::Consumable => 2,
        ItemClass::Tool => 3,
    }
}

/// Whether the `cells_wide` by `cells_high` box with its top left at (`column`, `row`) is free
/// on `taken`, whose rows below its end are all free.
fn is_free(
    taken: &[Vec<bool>],
    column: usize,
    row: usize,
    cells_wide: usize,
    cells_high: usize,
) -> bool {
    (row..row + cells_high).all(|y| {
        taken
            .get(y)
            .is_none_or(|cells| cells[column..column + cells_wide].iter().all(|used| !used))
    })
}

/// The first free spot, as (column, row), for a box of `cells_wide` by `cells_high` on a grid
/// `columns` wide, scanning rows top to bottom and columns left to right. A row past the end of
/// `taken` is free, so a spot is always found.
fn first_fit(
    taken: &[Vec<bool>],
    columns: usize,
    cells_wide: usize,
    cells_high: usize,
) -> (usize, usize) {
    let mut row = 0;
    loop {
        let free = (0..=columns - cells_wide)
            .find(|&column| is_free(taken, column, row, cells_wide, cells_high));
        if let Some(column) = free {
            return (column, row);
        }
        row += 1;
    }
}

/// Places every item of `items` on a grid `width` cells wide, biggest first, and returns one
/// [`Placed`] per item in reading order: by row, then column.
///
/// Items are taken by cells (`width` times `height`) descending, then class (weapon, gear,
/// consumable, tool), then name, then position in `items`. Each takes the first free spot that
/// fits, scanning rows top to bottom and columns left to right, so the grid grows a row whenever
/// one is needed and nothing is refused. An item wider than the grid is placed at, and ranked
/// by, the grid's width; a `width` of 0 is treated as 1.
///
/// Pure and total: the same input always gives the same placements.
#[must_use]
pub fn arrange(items: &[GridItem], width: u16) -> Vec<Placed> {
    let columns = usize::from(width.max(1));
    let span = |item: &GridItem| {
        (
            usize::from(item.size.width).min(columns),
            usize::from(item.size.height),
        )
    };
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|&a, &b| {
        let (cells_a, cells_b) = (span(&items[a]), span(&items[b]));
        (cells_b.0 * cells_b.1)
            .cmp(&(cells_a.0 * cells_a.1))
            .then_with(|| class_rank(items[a].class).cmp(&class_rank(items[b].class)))
            .then_with(|| items[a].name.cmp(&items[b].name))
            .then_with(|| a.cmp(&b))
    });

    let mut taken: Vec<Vec<bool>> = Vec::new();
    let mut placed = Vec::with_capacity(items.len());
    for index in order {
        let (cells_wide, cells_high) = span(&items[index]);
        let (column, row) = first_fit(&taken, columns, cells_wide, cells_high);
        if taken.len() < row + cells_high {
            taken.resize(row + cells_high, vec![false; columns]);
        }
        for cells in &mut taken[row..row + cells_high] {
            cells[column..column + cells_wide].fill(true);
        }
        placed.push(Placed {
            index,
            column: u16::try_from(column).unwrap_or(u16::MAX),
            row: u16::try_from(row).unwrap_or(u16::MAX),
        });
    }
    placed.sort_by_key(|spot| (spot.row, spot.column));
    placed
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn item(width: u8, height: u8, class: ItemClass, name: &str) -> GridItem {
        GridItem {
            size: Size { width, height },
            class,
            name: name.to_owned(),
        }
    }

    fn one_cell(class: ItemClass, name: &str) -> GridItem {
        item(1, 1, class, name)
    }

    /// Where the item at `index` of the input was placed, as (column, row).
    fn at(placed: &[Placed], index: usize) -> (u16, u16) {
        let found: Vec<&Placed> = placed.iter().filter(|p| p.index == index).collect();
        assert_eq!(found.len(), 1, "one placement for item {index}: {placed:?}");
        (found[0].column, found[0].row)
    }

    /// The input indices in the order the grid reads left to right, then top to bottom.
    fn reading(placed: &[Placed]) -> Vec<usize> {
        let mut spots: Vec<&Placed> = placed.iter().collect();
        spots.sort_by_key(|p| (p.row, p.column));
        spots.iter().map(|p| p.index).collect()
    }

    #[test]
    fn bigger_items_come_first_in_reading_order() {
        let items = [
            one_cell(ItemClass::Consumable, "Bandage"),
            item(2, 2, ItemClass::Gear, "Backpack"),
            item(1, 2, ItemClass::Gear, "Magazine"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(at(&placed, 1), (0, 0), "the backpack, 4 cells");
        assert_eq!(at(&placed, 2), (2, 0), "the magazine, 2 cells");
        assert_eq!(at(&placed, 0), (3, 0), "the bandage, 1 cell");
        assert_eq!(placed.len(), 3);
    }

    #[test]
    fn equal_sizes_order_by_class_then_name() {
        let items = [
            one_cell(ItemClass::Consumable, "Bandage"),
            one_cell(ItemClass::Tool, "Wrench"),
            one_cell(ItemClass::Consumable, "Antiseptic"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(reading(&placed), [2, 0, 1], "Antiseptic, Bandage, Wrench");
        assert_eq!(at(&placed, 2), (0, 0));
        assert_eq!(at(&placed, 0), (1, 0));
        assert_eq!(at(&placed, 1), (2, 0));
    }

    #[test]
    fn classes_rank_weapon_then_gear_then_consumable_then_tool() {
        let items = [
            one_cell(ItemClass::Tool, "A"),
            one_cell(ItemClass::Consumable, "B"),
            one_cell(ItemClass::Gear, "C"),
            one_cell(ItemClass::Weapon, "D"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(reading(&placed), [3, 2, 1, 0]);
    }

    #[test]
    fn a_bigger_item_comes_before_a_smaller_one_of_an_earlier_class_and_name() {
        let items = [
            one_cell(ItemClass::Weapon, "A"),
            item(2, 1, ItemClass::Tool, "Z"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(at(&placed, 1), (0, 0));
        assert_eq!(at(&placed, 0), (2, 0));
    }

    #[test]
    fn a_tall_item_counts_its_cells_not_its_width() {
        let items = [
            item(2, 1, ItemClass::Tool, "Wide"),
            item(1, 3, ItemClass::Tool, "Tall"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(at(&placed, 1), (0, 0), "3 cells before 2");
        assert_eq!(at(&placed, 0), (1, 0));

        let items = [
            item(1, 5, ItemClass::Tool, "A"),
            item(2, 3, ItemClass::Tool, "Z"),
        ];

        let placed = arrange(&items, 8);

        assert_eq!(
            at(&placed, 1),
            (0, 0),
            "6 cells before 5, whatever the names"
        );
        assert_eq!(at(&placed, 0), (2, 0));
    }

    #[test]
    fn identical_items_keep_their_input_order() {
        let items = vec![one_cell(ItemClass::Tool, "Rag"); 40];

        let placed = arrange(&items, 8);

        for index in 0..40_u16 {
            assert_eq!(
                at(&placed, usize::from(index)),
                (index % 8, index / 8),
                "item {index}"
            );
        }
    }

    #[test]
    fn an_item_wider_than_the_grid_is_clamped_to_it() {
        let items = [
            item(5, 2, ItemClass::Weapon, "Long rifle"),
            one_cell(ItemClass::Tool, "Rag"),
        ];

        let placed = arrange(&items, 3);

        assert_eq!(at(&placed, 0), (0, 0));
        assert_eq!(
            at(&placed, 1),
            (0, 2),
            "the clamped rifle fills columns 0 to 2 of rows 0 and 1"
        );

        let items = [
            item(5, 1, ItemClass::Weapon, "A"),
            item(2, 2, ItemClass::Tool, "Z"),
        ];

        let placed = arrange(&items, 3);

        assert_eq!(at(&placed, 1), (0, 0), "4 cells outrank the clamped 3");
        assert_eq!(at(&placed, 0), (0, 2));
    }

    #[test]
    fn a_width_of_zero_is_treated_as_one() {
        let items = [
            one_cell(ItemClass::Tool, "B"),
            item(3, 1, ItemClass::Tool, "A"),
            one_cell(ItemClass::Tool, "C"),
        ];

        let placed = arrange(&items, 0);

        assert_eq!(at(&placed, 1), (0, 0));
        assert_eq!(at(&placed, 0), (0, 1));
        assert_eq!(at(&placed, 2), (0, 2));
    }

    #[test]
    fn rows_fill_to_the_width_before_a_new_row_starts() {
        let items = [
            one_cell(ItemClass::Tool, "A"),
            one_cell(ItemClass::Tool, "B"),
            one_cell(ItemClass::Tool, "C"),
            one_cell(ItemClass::Tool, "D"),
        ];

        let placed = arrange(&items, 3);

        assert_eq!(at(&placed, 0), (0, 0));
        assert_eq!(at(&placed, 1), (1, 0));
        assert_eq!(at(&placed, 2), (2, 0));
        assert_eq!(at(&placed, 3), (0, 1));
    }

    #[test]
    fn a_small_item_takes_the_first_gap_beside_a_big_one() {
        let items = [
            item(2, 2, ItemClass::Gear, "Big"),
            item(2, 1, ItemClass::Gear, "Wide"),
            one_cell(ItemClass::Tool, "C"),
            one_cell(ItemClass::Tool, "D"),
        ];

        let placed = arrange(&items, 3);

        assert_eq!(at(&placed, 0), (0, 0));
        assert_eq!(at(&placed, 1), (0, 2), "no room beside Big for two across");
        assert_eq!(at(&placed, 2), (2, 0), "the gap beside Big, top first");
        assert_eq!(at(&placed, 3), (2, 1));
        assert_eq!(
            placed.iter().map(|p| p.index).collect::<Vec<_>>(),
            [0, 2, 3, 1],
            "returned in reading order, by row then column"
        );
    }

    #[test]
    fn items_with_a_zero_side_are_placed_once_and_never_displace_the_others() {
        let items = [
            one_cell(ItemClass::Tool, "A"),
            item(0, 0, ItemClass::Tool, "B"),
            item(0, 3, ItemClass::Weapon, "C"),
            item(4, 0, ItemClass::Gear, "D"),
            item(2, 2, ItemClass::Gear, "E"),
            one_cell(ItemClass::Tool, "F"),
        ];
        let normal = [0_usize, 4, 5];

        for width in [0, 1, 8, u16::MAX] {
            let placed = arrange(&items, width);

            let mut indices: Vec<usize> = placed.iter().map(|p| p.index).collect();
            indices.sort_unstable();
            assert_eq!(indices, [0, 1, 2, 3, 4, 5], "width {width}");
            let columns = width.max(1);
            let rects: Vec<(u16, u16, u16, u16)> = normal
                .iter()
                .map(|&index| {
                    let (column, row) = at(&placed, index);
                    let size = items[index].size;
                    (
                        column,
                        row,
                        u16::from(size.width).min(columns),
                        u16::from(size.height),
                    )
                })
                .collect();
            for (i, a) in rects.iter().enumerate() {
                assert!(a.0 + a.2 <= columns, "width {width}: {a:?} inside");
                for b in &rects[i + 1..] {
                    let apart = a.0 + a.2 <= b.0
                        || b.0 + b.2 <= a.0
                        || a.1 + a.3 <= b.1
                        || b.1 + b.3 <= a.1;
                    assert!(apart, "width {width}: {a:?} overlaps {b:?}");
                }
            }
        }
    }

    #[test]
    fn arranging_nothing_places_nothing_at_any_width() {
        for width in [0, 1, 8] {
            assert_eq!(arrange(&[], width), [], "width {width}");
        }
    }

    #[test]
    fn a_hundred_one_cell_items_fill_thirteen_rows_of_eight_and_none_is_refused() {
        let items = vec![one_cell(ItemClass::Tool, "Rag"); 100];

        let placed = arrange(&items, 8);

        assert_eq!(placed.len(), 100);
        let mut spots: Vec<(u16, u16)> = placed.iter().map(|p| (p.column, p.row)).collect();
        spots.sort_unstable();
        spots.dedup();
        assert_eq!(spots.len(), 100, "no two share a cell");
        assert_eq!(placed.iter().map(|p| p.row).min(), Some(0));
        assert_eq!(placed.iter().map(|p| p.row).max(), Some(12));
        assert!(placed.iter().all(|p| p.column < 8));
    }

    fn class_of(index: u8) -> ItemClass {
        [
            ItemClass::Weapon,
            ItemClass::Consumable,
            ItemClass::Tool,
            ItemClass::Gear,
        ][usize::from(index % 4)]
    }

    proptest! {
        #[test]
        fn items_past_the_first_row_go_on_new_rows_and_none_overlap(
            specs in prop::collection::vec((1u8..=6, 1u8..=4, 0u8..4, "[a-c]{0,2}"), 0..24),
            width in 1u16..=10,
        ) {
            let items: Vec<GridItem> = specs
                .iter()
                .map(|(w, h, class, name)| item(*w, *h, class_of(*class), name))
                .collect();

            let placed = arrange(&items, width);

            prop_assert_eq!(placed.len(), items.len());
            let mut seen = vec![false; items.len()];
            let mut rects = Vec::new();
            for p in &placed {
                prop_assert!(p.index < items.len(), "index in range: {:?}", p);
                prop_assert!(!seen[p.index], "one placement per item: {:?}", placed);
                seen[p.index] = true;
                let size = items[p.index].size;
                let w = u16::from(size.width).min(width);
                let h = u16::from(size.height);
                prop_assert!(p.column + w <= width, "inside the width: {:?}", p);
                rects.push((p.column, p.row, w, h));
            }
            for (i, a) in rects.iter().enumerate() {
                for b in &rects[i + 1..] {
                    let apart = a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0
                        || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                    prop_assert!(apart, "{:?} overlaps {:?}", a, b);
                }
            }
        }
    }
}

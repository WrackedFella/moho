//! Which row of a list sits on a cell or in a slot.

use moho_ui_shell::{GridCell, GridPos, ItemList, ListId, ListLayout, ListRow, Place, SlotId};

use super::occupant_at;
use crate::menu::MenuAction;

fn at(column: u16, row: u16) -> Place {
    Place::Cell(GridPos { column, row })
}

fn on_grid(index: u32, column: u16, row: u16, width: u16, height: u16) -> ListRow<MenuAction> {
    ListRow {
        cell: Some(GridCell {
            at: GridPos { column, row },
            width,
            height,
        }),
        ..ListRow::new(format!("row {index}"), MenuAction::Item(index))
    }
}

fn in_slot(index: u32, slot: u32) -> ListRow<MenuAction> {
    ListRow {
        slot: Some(SlotId(slot)),
        ..ListRow::new(format!("row {index}"), MenuAction::Item(index))
    }
}

fn list_of(layout: ListLayout, rows: Vec<ListRow<MenuAction>>) -> ItemList<MenuAction> {
    ItemList {
        id: ListId(1),
        header: "List".into(),
        layout,
        rows,
    }
}

fn grid(rows: Vec<ListRow<MenuAction>>) -> ItemList<MenuAction> {
    list_of(
        ListLayout::Grid {
            width: 8,
            empty_rows: 1,
        },
        rows,
    )
}

#[test]
fn occupant_at_finds_the_row_covering_the_cell() {
    let list = grid(vec![
        on_grid(0, 1, 1, 2, 2),
        on_grid(1, 5, 0, 1, 1),
        on_grid(2, 2, 2, 1, 1),
    ]);

    let one_by_one = occupant_at(&list, at(5, 0));
    let corner = occupant_at(&list, at(1, 1));
    let far_edge_of_the_wide_item = occupant_at(&list, at(2, 1));
    let bottom_left_of_the_wide_item = occupant_at(&list, at(1, 2));
    let overlapped_by_a_later_row = occupant_at(&list, at(2, 2));
    let empty = occupant_at(&list, at(0, 0));
    let just_right_of_the_wide_item = occupant_at(&list, at(3, 1));
    let just_below_the_wide_item = occupant_at(&list, at(1, 3));

    assert_eq!(one_by_one, Some(1));
    assert_eq!(corner, Some(0), "the top-left cell of a multi-cell item");
    assert_eq!(far_edge_of_the_wide_item, Some(0));
    assert_eq!(bottom_left_of_the_wide_item, Some(0));
    assert_eq!(
        overlapped_by_a_later_row,
        Some(2),
        "where cells overlap, the later row wins"
    );
    assert_eq!(empty, None);
    assert_eq!(just_right_of_the_wide_item, None);
    assert_eq!(just_below_the_wide_item, None);
}

#[test]
fn occupant_at_on_a_slot_place_matches_the_row_whose_slot_is_equal() {
    let list = list_of(
        ListLayout::Rows,
        vec![
            in_slot(0, 3),
            in_slot(1, 7),
            ListRow::new("free", MenuAction::Item(2)),
        ],
    );

    let first = occupant_at(&list, Place::Slot(SlotId(3)));
    let second = occupant_at(&list, Place::Slot(SlotId(7)));
    let unnamed = occupant_at(&list, Place::Slot(SlotId(9)));

    assert_eq!(first, Some(0));
    assert_eq!(second, Some(1));
    assert_eq!(unnamed, None);
}

#[test]
fn occupant_at_ignores_rows_of_the_other_kind_of_place() {
    let list = list_of(
        ListLayout::Rows,
        vec![
            in_slot(0, 0),
            ListRow {
                cell: Some(GridCell {
                    at: GridPos { column: 0, row: 0 },
                    width: 1,
                    height: 1,
                }),
                ..ListRow::new("cell only", MenuAction::Item(1))
            },
        ],
    );

    let a_cell_over_a_slot_row = occupant_at(&list, at(0, 0));
    let slot_zero = occupant_at(&list, Place::Slot(SlotId(0)));

    assert_eq!(
        a_cell_over_a_slot_row,
        Some(1),
        "only the row with that cell"
    );
    assert_eq!(slot_zero, Some(0), "only the row with that slot");
}

#[test]
fn occupant_at_near_the_largest_column_and_row_does_not_overflow() {
    let list = grid(vec![
        on_grid(0, 65534, 65534, 5, 5),
        on_grid(1, 65535, 65535, 1, 1),
    ]);

    let in_the_wide_one = occupant_at(&list, at(65535, 65534));
    let in_the_last_cell = occupant_at(&list, at(65535, 65535));
    let before_both = occupant_at(&list, at(65533, 65534));
    let alone = occupant_at(&grid(vec![on_grid(0, 65535, 0, 1, 1)]), at(65535, 0));

    assert_eq!(in_the_wide_one, Some(0));
    assert_eq!(in_the_last_cell, Some(1));
    assert_eq!(before_both, None);
    assert_eq!(alone, Some(0));
}

#[test]
fn occupant_at_on_an_empty_list_is_none() {
    let list = grid(Vec::new());

    assert_eq!(occupant_at(&list, at(0, 0)), None);
    assert_eq!(occupant_at(&list, Place::Slot(SlotId(0))), None);
}

#[test]
fn occupant_at_a_cell_of_size_zero_covers_its_own_cell_only() {
    let list = grid(vec![on_grid(0, 2, 2, 0, 0)]);
    let wide_only = grid(vec![on_grid(0, 2, 2, 0, 3)]);
    let tall_only = grid(vec![on_grid(0, 2, 2, 3, 0)]);

    assert_eq!(occupant_at(&list, at(2, 2)), Some(0));
    assert_eq!(
        occupant_at(&list, at(3, 2)),
        None,
        "not the cell to the right"
    );
    assert_eq!(occupant_at(&list, at(2, 3)), None, "not the cell below");
    assert_eq!(occupant_at(&wide_only, at(2, 4)), Some(0));
    assert_eq!(occupant_at(&wide_only, at(3, 2)), None);
    assert_eq!(occupant_at(&tall_only, at(4, 2)), Some(0));
    assert_eq!(occupant_at(&tall_only, at(2, 3)), None);
}

#[test]
fn occupant_at_skips_a_grid_row_without_a_cell() {
    let list = grid(vec![
        ListRow::new("no cell", MenuAction::Item(0)),
        on_grid(1, 0, 0, 1, 1),
    ]);

    assert_eq!(occupant_at(&list, at(0, 0)), Some(1));
    assert_eq!(occupant_at(&list, at(1, 0)), None);
}

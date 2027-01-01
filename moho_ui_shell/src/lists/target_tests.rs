//! With an item held to move on a grid, exactly one box is outlined: the item it is over, whole,
//! or else the place it would land. The drop names the item that was outlined.

use moho_input::key::Key;

use super::fixtures::{
    CELL, FOCUS, GEAR_SLOTS_LEFT, SIZE, box_of, cell_of, drag, drag_in, gcell, gear_stack,
    grid_list, hold, lists_of, marked_cells, on_grid, over, over_cell, press, quiet, rb_stack,
    selected,
};
use super::{GridPos, ListId, Place, Rect, SlotId};
use crate::menu::{MenuEvent, MenuStack};

/// The left edge of the pack grid, 8 cells of 48 points centred in the 1280 point window.
const LEFT: f32 = 448.0;
/// The left edge of the inventory grid beside the gear panel.
const GEAR_GRID_LEFT: f32 = 344.0;

/// A requested move as `(item, from, to, at, onto)`.
type Dropped = (u32, ListId, ListId, Option<Place>, Option<u32>);

/// One 8-wide grid (list 1) and a spare row:
///
/// ```text
///   col  0 1 2 3 4 5
///  row 0 M . P P . A
///  row 1 M . R R
/// ```
///
/// M the magazine 1 (1 by 2), P the pistol 2 (2 by 1), A the ammo box 3, R the rifle 4 (2 by 1).
fn pack_rows(with_pistol: bool) -> Vec<crate::lists::ListRow<u32>> {
    let mut rows = vec![on_grid("Magazine", 1, gcell(0, 0, 1, 2))];
    if with_pistol {
        rows.push(on_grid("Pistol", 2, gcell(2, 0, 2, 1)));
    }
    rows.push(on_grid("Ammo", 3, gcell(5, 0, 1, 1)));
    rows.push(on_grid("Rifle", 4, gcell(2, 1, 2, 1)));
    rows
}

fn pack() -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(pack_data(true));
    stack
}

fn pack_data(with_pistol: bool) -> super::ItemLists<u32> {
    lists_of(vec![grid_list(1, "Pack", 8, pack_rows(with_pistol))])
}

/// A point over the middle of the cell at `column` and `row` of the pack grid.
fn at(column: u16, row: u16) -> [f32; 2] {
    over_cell(LEFT, CELL, column, row)
}

/// The box of the pack grid's cells `width` by `height` from `column` and `row`.
fn area(column: u16, row: u16, width: u16, height: u16) -> Rect {
    box_of(LEFT, CELL, &gcell(column, row, width, height))
}

/// Every box drawn in the focus colour, the place marker included.
fn outlines(stack: &MenuStack<u32>) -> Vec<Rect> {
    stack
        .cells(SIZE)
        .into_iter()
        .filter(|cell| cell.color == FOCUS)
        .map(|cell| cell.rect)
        .collect()
}

/// The move requests since the last call, with their cells and the item they name; any other
/// event but a selection change fails the test.
fn drops(stack: &mut MenuStack<u32>) -> Vec<Dropped> {
    quiet(stack.take_events())
        .into_iter()
        .map(|event| match event {
            MenuEvent::MoveRequested {
                item,
                from,
                to,
                at,
                onto,
            } => (item, from, to, at, onto),
            other => panic!("expected only move requests, got {other:?}"),
        })
        .collect()
}

fn cell(column: u16, row: u16) -> Option<Place> {
    Some(Place::Cell(GridPos { column, row }))
}

#[test]
fn a_dragged_item_over_another_outlines_only_that_item_whole() {
    let mut stack = pack();

    stack.click(at(5, 0), SIZE, false);
    stack.hover(at(0, 0), SIZE);
    let over_the_upper_cell = outlines(&stack);
    stack.hover(at(0, 1), SIZE);
    let over_the_lower_cell = outlines(&stack);

    assert_eq!(over_the_upper_cell, [area(0, 0, 1, 2)]);
    assert_eq!(over_the_lower_cell, [area(0, 0, 1, 2)]);
    assert_eq!(marked_cells(&stack), ["» Ammo"], "the ammo box stays held");
}

#[test]
fn an_item_moved_by_the_keys_over_another_outlines_only_that_item_whole() {
    let mut stack = pack();

    hold(&mut stack, at(5, 0));
    for _ in 0..5 {
        press(&mut stack, Key::ArrowLeft);
    }
    let over_the_upper_cell = outlines(&stack);
    press(&mut stack, Key::ArrowDown);
    let over_the_lower_cell = outlines(&stack);
    stack.take_events();
    press(&mut stack, Key::Enter);

    assert_eq!(over_the_upper_cell, [area(0, 0, 1, 2)]);
    assert_eq!(over_the_lower_cell, [area(0, 0, 1, 2)]);
    assert_eq!(
        drops(&mut stack),
        [(3, ListId(1), ListId(1), cell(0, 1), Some(1))],
        "Enter names the magazine it is over"
    );
}

#[test]
fn leaving_an_item_for_an_empty_cell_outlines_only_where_it_would_land() {
    let mut stack = pack();

    stack.click(at(0, 0), SIZE, false);
    stack.hover(at(2, 0), SIZE);
    let over_the_pistol = outlines(&stack);
    stack.hover(at(4, 0), SIZE);
    let over_empty_cells = outlines(&stack);

    assert_eq!(over_the_pistol, [area(2, 0, 2, 1)]);
    assert_eq!(
        over_empty_cells,
        [area(4, 0, 1, 2)],
        "the magazine's own size, and the pistol is no longer outlined"
    );
}

#[test]
fn over_its_own_cells_a_dragged_item_outlines_where_it_would_land_and_names_none() {
    let mut stack = pack();

    stack.click(at(0, 0), SIZE, false);
    stack.hover(at(0, 1), SIZE);
    let shown = outlines(&stack);
    stack.left_release(at(0, 1), SIZE);

    assert_eq!(shown, [area(0, 1, 1, 2)]);
    assert_eq!(
        drops(&mut stack),
        [(1, ListId(1), ListId(1), cell(0, 1), None)],
        "one cell down, and no item is named"
    );
}

#[test]
fn a_drop_names_the_outlined_item_when_its_corner_lands_elsewhere() {
    let mut stack = pack();

    stack.click(at(0, 1), SIZE, false);
    stack.hover(at(3, 1), SIZE);
    let shown = outlines(&stack);
    stack.left_release(at(3, 1), SIZE);
    let by_the_pointer = drops(&mut stack);
    drag_in(&mut stack, SIZE, at(0, 1), at(2, 0));
    let at_the_edge = drops(&mut stack);

    assert_eq!(shown, [area(2, 1, 2, 1)], "the rifle, whole");
    assert_eq!(
        by_the_pointer,
        [(1, ListId(1), ListId(1), cell(3, 0), Some(4))],
        "the corner is a row above the rifle, and the rifle is named"
    );
    assert_eq!(
        at_the_edge,
        [(1, ListId(1), ListId(1), cell(2, 0), Some(2))],
        "the corner stops at the top row, and the pistol under the pointer is named"
    );
}

#[test]
fn a_drop_on_an_items_edge_names_what_was_outlined() {
    let mut stack = pack();
    let pistol = cell_of(&stack, "Pistol").rect;
    let on_its_edge = [pistol.min[0], f32::midpoint(pistol.min[1], pistol.max[1])];

    stack.click(at(5, 0), SIZE, false);
    stack.hover(on_its_edge, SIZE);
    let shown = outlines(&stack);
    stack.left_release(on_its_edge, SIZE);

    assert_eq!(shown, [pistol]);
    assert_eq!(
        drops(&mut stack),
        [(3, ListId(1), ListId(1), cell(2, 0), Some(2))]
    );
}

#[test]
fn a_held_item_whose_target_goes_shows_where_it_would_land() {
    let mut stack = pack();

    stack.click(at(5, 0), SIZE, false);
    stack.hover(at(2, 0), SIZE);
    let with_the_pistol = outlines(&stack);
    stack.set_lists(pack_data(false));
    let without = outlines(&stack);
    stack.left_release(at(2, 0), SIZE);

    assert_eq!(with_the_pistol, [area(2, 0, 2, 1)]);
    assert_eq!(without, [area(2, 0, 1, 1)], "the ammo box's own size");
    assert_eq!(
        drops(&mut stack),
        [(3, ListId(1), ListId(1), cell(2, 0), None)],
        "the gone pistol is not named"
    );
}

#[test]
fn a_drop_on_a_slot_names_the_item_in_it_and_none_for_an_empty_one() {
    let mut stack = gear_stack();
    let medkit = over_cell(GEAR_GRID_LEFT, CELL, 4, 0);
    let armor = over_cell(GEAR_SLOTS_LEFT, CELL, 1, 1);
    let helmet = over_cell(GEAR_SLOTS_LEFT, CELL, 1, 0);

    drag_in(&mut stack, SIZE, medkit, armor);
    let filled = drops(&mut stack);
    drag_in(&mut stack, SIZE, medkit, helmet);
    let empty = drops(&mut stack);

    assert_eq!(
        filled,
        [(
            2,
            ListId(10),
            ListId(40),
            Some(Place::Slot(SlotId(3))),
            Some(10)
        )],
        "the vest in the Armor slot"
    );
    assert_eq!(
        empty,
        [(
            2,
            ListId(10),
            ListId(40),
            Some(Place::Slot(SlotId(1))),
            None
        )],
        "nothing in the Helmet slot"
    );
}

#[test]
fn a_drop_on_a_rows_list_names_the_row_there() {
    let mut by_click = rb_stack();
    let mut by_enter = rb_stack();

    drag(&mut by_click, over(0, 2, 0), over(1, 2, 1));
    hold(&mut by_enter, over(0, 2, 0));
    by_enter.hover(over(1, 2, 1), SIZE);
    by_enter.take_events();
    press(&mut by_enter, Key::Enter);

    assert_eq!(
        by_click.take_events(),
        [
            selected(10, 7),
            MenuEvent::MoveRequested {
                item: 10,
                from: ListId(7),
                to: ListId(8),
                at: None,
                onto: Some(21),
            }
        ],
        "the flask under the pointer"
    );
    assert_eq!(
        drops(&mut by_enter),
        [(10, ListId(7), ListId(8), None, Some(21))],
        "the focused flask"
    );
}

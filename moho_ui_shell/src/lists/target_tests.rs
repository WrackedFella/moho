//! With an item held to move on a grid, exactly one box is outlined: the item it is over, whole,
//! or else the place it would land. The drop names the item that was outlined.

use moho_input::key::Key;

use super::fixtures::{
    CELL, FOCUS, GEAR_SLOTS_LEFT, SIZE, box_of, carried, cell_of, drag, drag_in, dropped, gcell,
    gear_stack, grid_list, hold, lists_of, marked_cells, on_grid, over, over_cell, press, presses,
    quiet, rb_stack, selected,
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
            carried(10, 7),
            dropped(),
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

/// One 8-wide grid (list 1) holding `rows`.
fn grid_of(rows: Vec<crate::lists::ListRow<u32>>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(lists_of(vec![grid_list(1, "Pack", 8, rows)]));
    stack
}

#[test]
fn over_overlapping_items_the_later_one_is_outlined_and_named() {
    let build = |rows| grid_of(rows);
    let mut under = build(vec![
        on_grid("Under", 1, gcell(1, 0, 2, 1)),
        on_grid("Over", 2, gcell(2, 0, 2, 1)),
        on_grid("Ammo", 3, gcell(6, 0, 1, 1)),
    ]);
    let mut held_on_top = build(vec![
        on_grid("Base", 1, gcell(2, 0, 3, 1)),
        on_grid("Held", 2, gcell(3, 0, 2, 1)),
    ]);

    under.click(at(6, 0), SIZE, false);
    under.hover(at(2, 0), SIZE);
    let later = outlines(&under);
    under.left_release(at(2, 0), SIZE);
    held_on_top.click(at(4, 0), SIZE, false);
    held_on_top.hover(at(3, 0), SIZE);
    let beneath = outlines(&held_on_top);
    held_on_top.left_release(at(3, 0), SIZE);

    assert_eq!(later, [area(2, 0, 2, 1)]);
    assert_eq!(
        drops(&mut under),
        [(3, ListId(1), ListId(1), cell(2, 0), Some(2))]
    );
    assert_eq!(
        beneath,
        [area(2, 0, 3, 1)],
        "the held item is on top of the base but is never the target"
    );
    assert_eq!(
        drops(&mut held_on_top),
        [(2, ListId(1), ListId(1), cell(2, 0), Some(1))]
    );
}

#[test]
fn a_grid_that_shrinks_under_a_held_item_keeps_the_marker_inside_and_one_outline() {
    let shrunk = || {
        lists_of(vec![grid_list(
            1,
            "Pack",
            3,
            vec![
                on_grid("Ammo", 3, gcell(1, 0, 1, 1)),
                on_grid("Pistol", 2, gcell(2, 0, 1, 1)),
            ],
        )])
    };
    let mut over_pistol = pack();
    let mut over_nothing = pack();
    hold(&mut over_pistol, at(5, 0));
    hold(&mut over_nothing, at(5, 0));
    presses(&mut over_nothing, Key::ArrowDown, 2);

    over_pistol.set_lists(shrunk());
    over_nothing.set_lists(shrunk());
    let pistol = cell_of(&over_pistol, "Pistol").rect;
    let left = cell_of(&over_nothing, "» Ammo").rect.min[0] - CELL;
    let named = outlines(&over_pistol);
    let empty = outlines(&over_nothing);
    press(&mut over_pistol, Key::Enter);
    press(&mut over_nothing, Key::Enter);

    assert_eq!(named, [pistol], "column 5 clamps onto the pistol");
    assert_eq!(
        empty,
        [box_of(left, CELL, &gcell(2, 1, 1, 1))],
        "column 5, row 2 clamp to the spare row's last cell"
    );
    assert_eq!(
        drops(&mut over_pistol),
        [(3, ListId(1), ListId(1), cell(2, 0), Some(2))]
    );
    assert_eq!(
        drops(&mut over_nothing),
        [(3, ListId(1), ListId(1), cell(2, 1), None)]
    );
}

#[test]
fn a_corner_clamped_at_the_edge_still_names_and_outlines_the_item_pointed_at() {
    let mut stack = grid_of(vec![
        on_grid("Rail", 1, gcell(5, 0, 3, 1)),
        on_grid("Decoy", 4, gcell(0, 0, 1, 1)),
        on_grid("Target", 2, gcell(1, 0, 1, 1)),
    ]);

    stack.click(at(7, 0), SIZE, false);
    stack.hover(at(1, 0), SIZE);
    let shown = outlines(&stack);
    stack.left_release(at(1, 0), SIZE);

    assert_eq!(shown, [area(1, 0, 1, 1)]);
    assert_eq!(
        drops(&mut stack),
        [(1, ListId(1), ListId(1), cell(0, 0), Some(2))],
        "the corner stops at column 0 over the decoy, and the target is named"
    );
}

#[test]
fn a_target_scrolled_out_of_view_leaves_the_marker_outlined_and_a_partly_seen_one_outlined() {
    let mut stack = grid_of(vec![
        on_grid("Tall", 1, gcell(0, 8, 1, 3)),
        on_grid("Target", 2, gcell(3, 19, 1, 1)),
        on_grid("Far", 9, gcell(0, 40, 1, 1)),
    ]);

    stack.scroll(8.0, at(0, 0), SIZE);
    stack.click(at(0, 2), SIZE, false);
    stack.hover(at(3, 11), SIZE);
    let in_view = outlines(&stack);
    stack.scroll(-1.0, at(0, 0), SIZE);
    let partly = outlines(&stack);
    stack.scroll(-1.0, at(0, 0), SIZE);
    let gone = outlines(&stack);

    assert_eq!(in_view, [area(3, 11, 1, 1)]);
    assert_eq!(
        partly,
        [area(3, 12, 1, 1)],
        "the target, half below the band"
    );
    assert_eq!(
        gone,
        [area(3, 11, 1, 3)],
        "the target is out of view, so the place it would land is outlined"
    );
}

#[test]
fn enter_on_a_target_scrolled_out_of_view_names_none_while_the_marker_is_outlined() {
    let mut stack = grid_of(vec![
        on_grid("Ammo", 3, gcell(0, 8, 1, 1)),
        on_grid("Target", 2, gcell(0, 21, 1, 1)),
        on_grid("Far", 9, gcell(0, 40, 1, 1)),
    ]);

    stack.scroll(8.0, at(0, 0), SIZE);
    hold(&mut stack, at(0, 0));
    presses(&mut stack, Key::ArrowDown, 13);
    let seen = cell_of(&stack, "Target").rect;
    let named = outlines(&stack);
    stack.scroll(-6.0, at(0, 0), SIZE);
    let gone = outlines(&stack);
    stack.take_events();
    press(&mut stack, Key::Enter);

    assert_eq!(named, [seen], "in view, the target is outlined");
    let below = Rect {
        min: [seen.min[0], seen.min[1] + 6.0 * CELL],
        max: [seen.max[0], seen.max[1] + 6.0 * CELL],
    };
    assert_eq!(gone, [below], "out of view, the marker is the one outline");
    assert_eq!(
        drops(&mut stack),
        [(3, ListId(1), ListId(1), cell(0, 21), None)],
        "the item outlined, and named, is none"
    );
}

#[test]
fn enter_over_an_item_by_the_keys_names_it_and_over_an_empty_cell_names_none() {
    let mut over_pistol = pack();
    let mut over_empty = pack();
    hold(&mut over_pistol, at(5, 0));
    hold(&mut over_empty, at(5, 0));

    presses(&mut over_pistol, Key::ArrowLeft, 2);
    press(&mut over_pistol, Key::Enter);
    press(&mut over_empty, Key::ArrowRight);
    press(&mut over_empty, Key::Enter);

    assert_eq!(
        drops(&mut over_pistol),
        [(3, ListId(1), ListId(1), cell(3, 0), Some(2))]
    );
    assert_eq!(
        drops(&mut over_empty),
        [(3, ListId(1), ListId(1), cell(6, 0), None)]
    );
}

#[test]
fn an_item_sized_zero_counts_as_one_cell_and_is_outlined_and_named() {
    let mut stack = grid_of(vec![
        on_grid("Zero", 7, gcell(2, 0, 0, 0)),
        on_grid("Ammo", 3, gcell(5, 0, 1, 1)),
    ]);
    let zero = cell_of(&stack, "Zero").rect;

    stack.click(at(5, 0), SIZE, false);
    stack.hover(at(2, 0), SIZE);
    let shown = outlines(&stack);
    stack.left_release(at(2, 0), SIZE);

    assert_eq!(zero, area(2, 0, 1, 1));
    assert_eq!(shown, [zero]);
    assert_eq!(
        drops(&mut stack),
        [(3, ListId(1), ListId(1), cell(2, 0), Some(7))]
    );
}

#[test]
fn letting_go_outside_every_list_names_nothing_and_leaves_one_outline() {
    let outside = [2.0, 2.0];
    let mut dragged = pack();
    let mut by_keys = pack();

    dragged.click(at(5, 0), SIZE, false);
    dragged.hover(at(2, 0), SIZE);
    dragged.left_release(outside, SIZE);
    let after_drag = outlines(&dragged);
    hold(&mut by_keys, at(5, 0));
    by_keys.hover(at(2, 0), SIZE);
    by_keys.click(outside, SIZE, false);
    let while_held = outlines(&by_keys);

    assert_eq!(drops(&mut dragged), []);
    assert_eq!(after_drag, [area(2, 0, 2, 1)], "only the focused pistol");
    assert_eq!(drops(&mut by_keys), []);
    assert_eq!(while_held, [area(2, 0, 2, 1)], "still held over the pistol");
    assert_eq!(marked_cells(&by_keys), ["» Ammo"]);
}

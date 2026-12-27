//! A framed item screen: the frame, a well for each list and what draws and hits inside them.
//!
//! The numbers come from the screen's spacing: a window margin of 16, a frame padding of 24, 24
//! between wells and a well padding of 18, then in each well a 28-point title line and 8 points of
//! space before the body.

use moho_input::key::Key;

use super::fixtures::{
    COLOR, FOCUS, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, UNLOAD, action_picked, bandage,
    drag, find, gcell, grid_list, is_shown, list, lists_of, load, magazine, marked, on_grid,
    placements, pos, press, pressed_empty, rig, row, rows_named, selected, slot_part, slots_list,
    tip_texts, unload,
};
use super::{Frame, ItemList, ItemLists, ListId, ListRow, Place, Rect, Tooltip};
use crate::menu::MenuStack;
use crate::paint_role::PaintRole;
use crate::text::{Anchor, ScreenRect, ScreenText};
use crate::tooltip::{Fill, TooltipPaint};

const WELL_PADDING: f32 = 18.0;
const FRAME_PADDING: f32 = 24.0;
const GAP: f32 = 24.0;
const TITLE_LINE: f32 = 28.0;
const TITLE_SPACE: f32 = 8.0;
const EPSILON: f32 = 0.01;

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn framed_data(lists: Vec<ItemList<u32>>) -> ItemLists<u32> {
    ItemLists {
        frame: Some(Frame::default()),
        ..lists_of(lists)
    }
}

fn framed(lists: Vec<ItemList<u32>>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(framed_data(lists));
    stack
}

/// What the framed screen paints behind its lists: the frame, then each well.
fn backing_at(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<Fill> {
    stack
        .backing(size)
        .expect("a framed screen paints a frame and wells")
}

fn rect(min: [f32; 2], max: [f32; 2]) -> Rect {
    Rect { min, max }
}

fn assert_rect(found: Rect, expected: Rect, what: &str) {
    for axis in 0..2 {
        assert!(
            (found.min[axis] - expected.min[axis]).abs() < EPSILON
                && (found.max[axis] - expected.max[axis]).abs() < EPSILON,
            "{what}: {found:?} is not {expected:?}"
        );
    }
}

fn contains(outer: Rect, inner: Rect) -> bool {
    (0..2).all(|axis| {
        inner.min[axis] >= outer.min[axis] - EPSILON && inner.max[axis] <= outer.max[axis] + EPSILON
    })
}

fn overlaps(a: Rect, b: Rect) -> bool {
    (0..2).all(|axis| a.min[axis] < b.max[axis] && b.min[axis] < a.max[axis])
}

/// The top left of a well's body when its list has a title.
fn body_origin(well: Rect) -> [f32; 2] {
    [
        well.min[0] + WELL_PADDING,
        well.min[1] + WELL_PADDING + TITLE_LINE + TITLE_SPACE,
    ]
}

/// The right edge of a well's body.
fn body_right(well: Rect) -> f32 {
    well.max[0] - WELL_PADDING
}

/// The wells of a framed screen, left to right.
fn wells_at(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<Rect> {
    backing_at(stack, size)
        .iter()
        .skip(1)
        .map(|fill| fill.rect)
        .collect()
}

fn cell_labelled(stack: &MenuStack<u32>, size: [f32; 2], label: &str) -> super::CellPaint {
    stack
        .cells(size)
        .into_iter()
        .find(|cell| cell.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no cell {label:?}"))
}

/// Slots 6 cells wide, a grid of 14 and a grid of 5.
fn three_lists() -> Vec<ItemList<u32>> {
    vec![
        slots_list(
            1,
            "Gear",
            vec![slot_part(1, (0, 0), (6, 2), "Armor (empty)")],
            vec![],
        ),
        grid_list(2, "Pack", 14, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
        grid_list(3, "Crate", 5, vec![on_grid("Round", 2, gcell(0, 0, 1, 1))]),
    ]
}

#[test]
fn a_three_list_frame_is_centred_with_disjoint_wells_inside_it_at_each_window() {
    for (size, cell, frame_width, frame_height) in [
        ([1280.0, 720.0], 41.0, 1229.0, 608.0),
        ([1920.0, 1080.0], 60.0, 1704.0, 780.0),
        ([3440.0, 1440.0], 60.0, 1704.0, 780.0),
    ] {
        let stack = framed(three_lists());

        let fills = backing_at(&stack, size);
        let medkit = cell_labelled(&stack, size, "Medkit");
        let round = cell_labelled(&stack, size, "Round");

        let frame = fills[0].rect;
        let expected_frame = rect(
            [
                (size[0] - frame_width) / 2.0,
                (size[1] - frame_height) / 2.0,
            ],
            [
                (size[0] + frame_width) / 2.0,
                (size[1] + frame_height) / 2.0,
            ],
        );
        assert_rect(frame, expected_frame, &format!("frame at {size:?}"));
        assert_eq!(fills.len(), 4, "the frame and three wells at {size:?}");
        let mut left = frame.min[0] + FRAME_PADDING;
        let mut expected_wells = Vec::new();
        for columns in [6.0, 14.0, 5.0] {
            let width = columns * cell + 2.0 * WELL_PADDING;
            expected_wells.push(rect(
                [left, frame.min[1] + FRAME_PADDING],
                [left + width, frame.max[1] - FRAME_PADDING],
            ));
            left += width + GAP;
        }
        for (at, expected) in expected_wells.iter().enumerate() {
            assert_rect(
                fills[at + 1].rect,
                *expected,
                &format!("well {at} at {size:?}"),
            );
            assert!(
                contains(frame, fills[at + 1].rect),
                "well {at} in the frame"
            );
        }
        for (at, a) in expected_wells.iter().enumerate() {
            for (other, b) in expected_wells.iter().enumerate().skip(at + 1) {
                assert!(
                    !overlaps(*a, *b),
                    "wells {at} and {other} overlap at {size:?}"
                );
            }
        }
        for (label, found, well) in [
            ("Medkit", medkit.rect, fills[2].rect),
            ("Round", round.rect, fills[3].rect),
        ] {
            let origin = body_origin(well);
            assert_rect(
                found,
                rect(origin, [origin[0] + cell, origin[1] + cell]),
                &format!("{label} at {size:?}"),
            );
        }
    }
}

#[test]
fn each_framed_grids_cells_and_title_stay_in_its_well() {
    let stack = framed(vec![
        grid_list(
            1,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(7, 0, 1, 1)),
                on_grid("Flask", 3, gcell(7, 7, 1, 1)),
            ],
        ),
        grid_list(
            2,
            "Crate",
            8,
            vec![
                on_grid("Bandage", 4, gcell(0, 0, 1, 1)),
                on_grid("Stone", 5, gcell(4, 2, 2, 2)),
            ],
        ),
    ]);
    let wells = wells_at(&stack, SIZE);

    let texts = stack.texts(SIZE);
    let cells = stack.cells(SIZE);

    assert_eq!(wells.len(), 2);
    assert_eq!(cells.len(), 5);
    for (label, owner) in [
        ("Rifle", 0),
        ("Medkit", 0),
        ("Flask", 0),
        ("Bandage", 1),
        ("Stone", 1),
    ] {
        let cell = cells
            .iter()
            .find(|cell| cell.label.as_deref() == Some(label))
            .expect("the cell is drawn");
        assert!(contains(wells[owner], cell.rect), "{label} is in its well");
        assert!(contains(wells[owner], cell.clip), "{label}'s clip is too");
        assert!(!overlaps(wells[1 - owner], cell.rect), "{label} is alone");
    }
    for (title, owner) in [("Inventory", 0), ("Crate", 1)] {
        let text = find(&texts, title);
        let well = wells[owner];
        assert_eq!(text.anchor, Anchor::Left, "{title} is left-aligned");
        assert_eq!(text.size, 14.0, "{title}");
        assert!(
            (text.offset[0] - (well.min[0] + WELL_PADDING)).abs() < EPSILON,
            "{title} starts at its well's padding: {text:?}"
        );
        assert!(
            (SIZE[1] / 2.0 + text.offset[1] - (well.min[1] + WELL_PADDING + TITLE_LINE / 2.0))
                .abs()
                < EPSILON,
            "{title} is centred on its title line: {text:?}"
        );
    }
}

#[test]
fn a_drag_between_framed_grids_asks_for_the_move_to_that_cell() {
    let mut stack = framed(vec![
        grid_list(
            1,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            ],
        ),
        grid_list(
            2,
            "Crate",
            8,
            vec![on_grid("Bandage", 3, gcell(0, 0, 1, 1))],
        ),
    ]);
    let wells = wells_at(&stack, SIZE);
    let [first_left, top] = body_origin(wells[0]);
    let [second_left, _] = body_origin(wells[1]);
    let cell = cell_labelled(&stack, SIZE, "Medkit").rect.max[0]
        - cell_labelled(&stack, SIZE, "Medkit").rect.min[0];

    drag(
        &mut stack,
        [first_left + 4.5 * cell, top + 0.5 * cell],
        [second_left + 2.5 * cell, top + 1.5 * cell],
    );

    assert_eq!(
        placements(&mut stack),
        [(2, ListId(1), ListId(2), Some(Place::Cell(pos(2, 1))))]
    );
}

/// The rig (a rows list: the magazine with both actions, then a bandage) beside a grid of 8.
fn rig_and_pack() -> Vec<ItemList<u32>> {
    vec![
        rig(vec![magazine(vec![load(), unload()]), bandage()]),
        grid_list(
            8,
            "Pack",
            8,
            vec![
                on_grid("Rifle", 20, gcell(0, 0, 2, 1)),
                on_grid("Medkit", 21, gcell(2, 0, 1, 1)),
                on_grid("Plank", 22, gcell(0, 1, 1, 1)),
            ],
        ),
    ]
}

/// The rects of the open action list: the tail of the screen's rectangles.
fn action_rects(stack: &MenuStack<u32>, size: [f32; 2], count: usize) -> Vec<Rect> {
    let rects = stack.visible_rows(size);
    rects[rects.len() - count..].to_vec()
}

fn action_panel(stack: &MenuStack<u32>, size: [f32; 2]) -> TooltipPaint {
    let mut paints = stack.tooltips(size, &ten);
    assert_eq!(paints.len(), 1, "the action list is the one popup shown");
    let paint = paints.remove(0);
    assert_eq!(paint.role, PaintRole::ActionPanel);
    paint
}

#[test]
fn a_framed_action_list_sits_beside_its_row_inside_the_window() {
    let mut stack = framed(rig_and_pack());
    let wells = wells_at(&stack, SIZE);
    let [_, body_top] = body_origin(wells[0]);
    let window = rect([0.0, 0.0], SIZE);

    press(&mut stack, Key::Space);
    let actions = action_rects(&stack, SIZE, 2);
    let panel = action_panel(&stack, SIZE);
    let texts = stack.texts(SIZE);
    let cells = stack.cells(SIZE);

    assert_eq!(actions.len(), 2);
    assert!(
        actions
            .iter()
            .all(|rect| rect.min[0] >= body_right(wells[0])),
        "right of the row: {actions:?}"
    );
    assert!(
        actions.iter().all(|action| contains(window, *action)),
        "inside the window: {actions:?}"
    );
    assert!(
        (actions[0].min[1] - body_top).abs() < EPSILON,
        "level with the row: {actions:?}"
    );
    assert_eq!(actions[1].min[1], actions[0].max[1], "stacked");
    assert!(
        cells.iter().any(|cell| overlaps(cell.rect, actions[0])),
        "over the cells behind it"
    );
    assert!(
        actions.iter().all(|rect| contains(panel.panel, *rect)),
        "the panel holds the actions: {:?}",
        panel.panel
    );
    let labels: Vec<&str> = panel.texts.iter().map(|text| text.text.as_str()).collect();
    assert_eq!(labels, [LOAD_LABEL, "Unload"]);
    assert_eq!(
        [panel.texts[0].color, panel.texts[1].color],
        [FOCUS, COLOR],
        "the focused action keeps the focus colour"
    );
    for (text, rect) in panel.texts.iter().zip(&actions) {
        let y = SIZE[1] / 2.0 + text.offset[1];
        assert_eq!(text.anchor, Anchor::Left, "{:?} is left-aligned", text.text);
        let x = text.offset[0];
        assert!(
            (y - (rect.min[1] + rect.max[1]) / 2.0).abs() < EPSILON,
            "{:?} is drawn on its hit rect {rect:?}",
            text.text
        );
        assert!(
            x >= rect.min[0] - EPSILON && x <= rect.max[0] + EPSILON,
            "{:?} is drawn on its hit rect {rect:?}",
            text.text
        );
    }
    assert!(
        !is_shown(&texts, LOAD_LABEL) && !is_shown(&texts, "Unload"),
        "the labels are in the popup, not drawn twice"
    );
}

#[test]
fn a_framed_action_list_goes_left_of_an_item_when_the_right_has_no_room() {
    let size = [700.0, 720.0];
    let mut stack = framed(vec![grid_list(
        1,
        "Pack",
        8,
        vec![ListRow {
            actions: vec![load(), unload()],
            ..on_grid("Rifle", 20, gcell(7, 0, 1, 1))
        }],
    )]);
    let well = wells_at(&stack, size)[0];
    let [left, top] = body_origin(well);
    let item = cell_labelled(&stack, size, "Rifle").rect;

    stack.hover([item.min[0] + 30.0, top + 30.0], size);
    press(&mut stack, Key::Space);
    let actions = action_rects(&stack, size, 2);

    assert!(left < item.min[0], "the item is the last column");
    assert!(
        actions.iter().all(|rect| rect.max[0] <= item.min[0]),
        "left of the item: {actions:?} {item:?}"
    );
    assert!(
        actions
            .iter()
            .all(|rect| rect.min[0] >= 0.0 && rect.max[0] <= size[0]),
        "inside the window: {actions:?}"
    );
    assert_eq!(actions[0].min[1], top, "level with the item");
}

#[test]
fn a_click_on_a_framed_action_picks_it() {
    let right_clicked = || {
        let mut stack = framed(rig_and_pack());
        let well = wells_at(&stack, SIZE)[0];
        let [left, top] = body_origin(well);
        stack.right_click([left + 100.0, top + 16.0], SIZE);
        stack
    };
    let mut by_unload = right_clicked();
    let mut by_load = right_clicked();
    let at = |stack: &MenuStack<u32>, label: &str| {
        let panel = action_panel(stack, SIZE);
        let text = panel
            .texts
            .iter()
            .find(|text| text.text == label)
            .expect("the action is drawn");
        [
            (panel.panel.min[0] + panel.panel.max[0]) / 2.0,
            SIZE[1] / 2.0 + text.offset[1],
        ]
    };
    let on_unload = at(&by_unload, "Unload");
    let on_load = at(&by_load, LOAD_LABEL);

    by_unload.click(on_unload, SIZE, false);
    by_load.click(on_load, SIZE, false);

    assert_eq!(
        by_unload.take_events(),
        [action_picked(UNLOAD, 10, 7, None)],
        "the action under the text is the one picked"
    );
    assert_eq!(by_load.take_events(), []);
    assert_eq!(
        marked(&by_load),
        [PICKING_LOAD_FROM_MAGAZINE],
        "the first action asks for a second row"
    );
    assert!(
        !is_shown(&by_unload.texts(SIZE), "Unload"),
        "picking closes the list"
    );
    assert_eq!(
        by_unload.tooltips(SIZE, &ten).len(),
        1,
        "the tooltip is back"
    );
}

#[test]
fn a_press_on_a_title_padding_or_frame_is_pressed_empty_in_no_list() {
    let mut stack = framed(vec![
        list(1, "Rig", rows_named("r", 2, 1)),
        grid_list(2, "Pack", 4, vec![on_grid("Medkit", 9, gcell(0, 0, 1, 1))]),
    ]);
    let fills = backing_at(&stack, SIZE);
    let (frame, well, next) = (fills[0].rect, fills[1].rect, fills[2].rect);
    let middle = (well.min[1] + well.max[1]) / 2.0;
    let centre = (well.min[0] + well.max[0]) / 2.0;
    let [_, body_top] = body_origin(well);

    let outside_every_list = [
        ("the title", [centre, well.min[1] + WELL_PADDING + 14.0]),
        ("the padding above the title", [centre, well.min[1] + 9.0]),
        ("the padding left of the body", [well.min[0] + 9.0, middle]),
        ("the padding right of the body", [well.max[0] - 9.0, middle]),
        (
            "the space between the title and the body",
            [centre, body_top - 4.0],
        ),
        ("the padding below the body", [centre, well.max[1] - 9.0]),
        (
            "the gap between wells",
            [(well.max[0] + next.min[0]) / 2.0, middle],
        ),
        ("the frame's padding", [frame.min[0] + 12.0, middle]),
        ("the frame's foot", [centre, frame.max[1] - 12.0]),
        ("the window outside the frame", [5.0, 5.0]),
    ];
    let mut found = Vec::new();
    for (what, point) in outside_every_list {
        stack.click(point, SIZE, false);
        found.push((what, stack.take_events()));
    }
    stack.click([centre, body_top + 5.0 * 32.0], SIZE, false);
    let below_the_rows = stack.take_events();

    for (what, events) in found {
        assert_eq!(events, [pressed_empty(None)], "{what}");
    }
    assert_eq!(
        below_the_rows,
        [pressed_empty(Some(1))],
        "empty space in a body is still its list's"
    );
}

#[test]
fn a_long_title_and_an_overhanging_item_are_cut_at_the_well() {
    let long_title = "A title far longer than any well could hold across its width";
    let mut stack = framed(vec![
        ItemList {
            header: long_title.into(),
            ..list(
                1,
                "",
                vec![row(
                    "A row label that runs on past the end of the list it is in",
                    Some(7),
                    None,
                    1,
                )],
            )
        },
        grid_list(
            2,
            "Pack",
            4,
            vec![
                on_grid("Pole", 2, gcell(0, 0, 1, 1)),
                on_grid("Plank", 3, gcell(3, 0, 3, 1)),
            ],
        ),
    ]);
    let wells = wells_at(&stack, SIZE);
    let [rows_left, rows_top] = body_origin(wells[0]);
    let [grid_left, grid_top] = body_origin(wells[1]);

    let texts = stack.texts(SIZE);
    let plank = cell_labelled(&stack, SIZE, "Plank");
    let in_the_padding = [wells[1].max[0] - 9.0, grid_top + 30.0];
    let in_the_frame = [wells[1].max[0] + 15.0, grid_top + 30.0];
    let on_the_plank = [body_right(wells[1]) - 20.0, grid_top + 30.0];
    let mut hits = Vec::new();
    for point in [in_the_padding, in_the_frame, on_the_plank] {
        stack.click(point, SIZE, false);
        hits.push(stack.take_events());
    }

    let title = find(&texts, long_title);
    assert_eq!(
        title.clip,
        Some(ScreenRect {
            min: [
                wells[0].min[0] + WELL_PADDING,
                wells[0].min[1] + WELL_PADDING
            ],
            max: [
                wells[0].max[0] - WELL_PADDING,
                wells[0].min[1] + WELL_PADDING + TITLE_LINE
            ],
        }),
        "the title is cut to its line"
    );
    assert_eq!(title.anchor, Anchor::Left);
    for label in [
        "A row label that runs on past the end of the list it is in",
        "7",
    ] {
        let text = find(&texts, label);
        let clip = text
            .clip
            .unwrap_or_else(|| panic!("{label:?} is cut to its body: {text:?}"));
        assert!(
            clip.min[0] >= rows_left - EPSILON && clip.max[0] <= body_right(wells[0]) + EPSILON,
            "{label:?} is cut inside the body: {clip:?}"
        );
        assert!(
            clip.min[1] <= rows_top + 16.0 && clip.max[1] >= rows_top + 16.0,
            "{label:?}'s clip holds its line: {clip:?}"
        );
    }
    assert!(
        plank.rect.max[0] > wells[1].max[0],
        "the plank runs past the well"
    );
    assert_eq!(plank.clip.min[0], grid_left);
    assert_eq!(
        plank.clip.max[0],
        body_right(wells[1]),
        "the grid's band does not widen for it"
    );
    assert_eq!(
        hits,
        [
            vec![pressed_empty(None)],
            vec![pressed_empty(None)],
            vec![selected(3, 2)]
        ],
        "the overhang is neither hit nor drawn outside the body"
    );
}

#[test]
fn an_empty_title_takes_no_title_line() {
    let stack = framed(vec![
        grid_list(1, "Pack", 4, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
        grid_list(2, "", 4, vec![on_grid("Stone", 2, gcell(0, 0, 1, 1))]),
    ]);
    let wells = wells_at(&stack, SIZE);

    let titled = cell_labelled(&stack, SIZE, "Medkit").rect;
    let untitled = cell_labelled(&stack, SIZE, "Stone").rect;

    assert_eq!(titled.min[1], wells[0].min[1] + 18.0 + 28.0 + 8.0);
    assert_eq!(untitled.min[1], wells[1].min[1] + 18.0);
    assert_eq!(
        untitled.min[0],
        wells[1].min[0] + WELL_PADDING,
        "the body still starts at the padding"
    );
}

#[test]
fn a_framed_tooltip_sits_beside_the_focused_items_box() {
    let mut stack = framed(vec![grid_list(
        1,
        "Pack",
        8,
        vec![ListRow {
            tooltip: Some(Tooltip::from("Stops bleeding.")),
            ..on_grid("Bandage", 1, gcell(2, 1, 1, 1))
        }],
    )]);
    let item = cell_labelled(&stack, SIZE, "Bandage").rect;
    let well = wells_at(&stack, SIZE)[0];

    stack.hover(
        [
            (item.min[0] + item.max[0]) / 2.0,
            (item.min[1] + item.max[1]) / 2.0,
        ],
        SIZE,
    );
    let texts = tip_texts(&stack);

    let tip: &ScreenText = find(&texts, "Stops bleeding.");
    assert_eq!(
        tip.anchor,
        Anchor::Right,
        "left of the box, as the list is first"
    );
    assert!(
        (SIZE[0] + tip.offset[0] - (item.min[0] - 16.0)).abs() < EPSILON,
        "16 points off the box itself, not off the list's edge {}: {tip:?}",
        well.min[0]
    );
    let y = SIZE[1] / 2.0 + tip.offset[1];
    assert!(
        (item.min[1]..=item.max[1]).contains(&y),
        "level with the box {item:?}: {y}"
    );
}

#[test]
fn a_frame_with_no_lists_or_a_tiny_window_does_not_panic() {
    let some_lists = || {
        vec![
            ItemList {
                rows: vec![ListRow {
                    actions: vec![unload()],
                    tooltip: Some(Tooltip::from("A tip.")),
                    ..row("Magazine", Some(2), None, 1)
                }],
                ..list(1, "Rig", Vec::new())
            },
            grid_list(2, "Pack", 4, vec![on_grid("Medkit", 9, gcell(0, 0, 1, 1))]),
        ]
    };
    for size in [
        [0.0, 0.0],
        [1.0, 1.0],
        [100.0, 50.0],
        [10.0, 2000.0],
        [1280.0, 720.0],
    ] {
        for lists in [Vec::new(), some_lists()] {
            let count = lists.len();
            let mut stack = framed(lists);

            let fills = backing_at(&stack, size);
            let _ = (
                stack.texts(size),
                stack.cells(size),
                stack.visible_rows(size),
                stack.tooltips(size, &ten),
            );
            for key in [
                Key::ArrowRight,
                Key::ArrowDown,
                Key::Space,
                Key::ArrowDown,
                Key::Enter,
                Key::Escape,
                Key::Enter,
            ] {
                press(&mut stack, key);
            }
            for point in [
                [0.0, 0.0],
                [size[0] / 2.0, size[1] / 2.0],
                [size[0], size[1]],
            ] {
                stack.hover(point, size);
                stack.click(point, size, false);
                stack.left_release(point, size);
                stack.right_click(point, size);
            }
            stack.scroll(3.0, [0.0, 0.0], size);
            let _ = stack.take_events();

            assert_eq!(
                fills.len(),
                1 + count,
                "the frame and a well each at {size:?}"
            );
            for fill in fills {
                let rect = fill.rect;
                assert!(
                    rect.min.iter().chain(&rect.max).all(|v| v.is_finite()),
                    "finite at {size:?}: {rect:?}"
                );
                assert!(
                    rect.min[0] <= rect.max[0] && rect.min[1] <= rect.max[1],
                    "no negative size at {size:?}: {rect:?}"
                );
            }
        }
    }
}

fn data_framed_by(frame: Frame, lists: Vec<ItemList<u32>>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(frame),
        ..lists_of(lists)
    });
    stack
}

#[test]
fn a_framed_action_list_too_wide_for_either_side_is_clamped_into_the_window() {
    let size = [300.0, 720.0];
    let mut stack = framed(vec![grid_list(
        1,
        "Pack",
        8,
        vec![ListRow {
            actions: vec![load(), unload()],
            ..on_grid("Rifle", 20, gcell(3, 0, 1, 1))
        }],
    )]);
    let item = cell_labelled(&stack, size, "Rifle").rect;
    let window = rect([0.0, 0.0], size);

    stack.hover(
        [
            (item.min[0] + item.max[0]) / 2.0,
            (item.min[1] + item.max[1]) / 2.0,
        ],
        size,
    );
    press(&mut stack, Key::Space);
    let actions = action_rects(&stack, size, 2);
    let panel = action_panel(&stack, size);

    assert!(
        contains(window, panel.panel),
        "the panel is inside: {:?}",
        panel.panel
    );
    for (text, hit) in panel.texts.iter().zip(&actions) {
        assert!(contains(window, *hit), "{hit:?} is inside the window");
        let y = size[1] / 2.0 + text.offset[1];
        assert!(
            (y - (hit.min[1] + hit.max[1]) / 2.0).abs() < EPSILON,
            "{:?} is drawn on its hit rect {hit:?}",
            text.text
        );
        assert_eq!(text.anchor, Anchor::Left);
        assert!(
            text.offset[0] >= hit.min[0] - EPSILON && text.offset[0] <= hit.max[0] + EPSILON,
            "{:?} is drawn on its hit rect {hit:?}",
            text.text
        );
    }
}

#[test]
fn a_scrolled_framed_grid_clips_its_cells_to_its_body() {
    let mut items: Vec<ListRow<u32>> = (0..16u16)
        .map(|at| on_grid(&format!("r{at}"), u32::from(at) + 1, gcell(0, at, 1, 1)))
        .collect();
    items.push(on_grid("Tall", 99, gcell(1, 0, 1, 5)));
    let mut stack = framed(vec![grid_list(1, "Pack", 4, items)]);
    let well = wells_at(&stack, SIZE)[0];
    let [left, top] = body_origin(well);
    let body = rect([left, top], [body_right(well), well.max[1] - WELL_PADDING]);
    let _ = stack.texts(SIZE);

    stack.scroll(3.0, [0.0, 0.0], SIZE);
    let cells = stack.cells(SIZE);
    stack.click(
        [left + 30.0, well.min[1] + WELL_PADDING + 14.0],
        SIZE,
        false,
    );
    let on_the_title = stack.take_events();

    assert!(
        cells.iter().any(|cell| cell.rect.min[1] < top),
        "a cell passes above the body: {cells:?}"
    );
    for cell in &cells {
        assert!(
            contains(body, cell.clip),
            "{:?}'s clip {:?} is outside the body {body:?}",
            cell.label,
            cell.clip
        );
        if cell.rect.min[1] < top {
            assert_eq!(cell.clip.min[1], top, "{:?} is cut at the body", cell.label);
        }
    }
    assert_eq!(on_the_title, [pressed_empty(None)]);
}

#[test]
fn a_framed_tooltip_in_the_last_well_stays_on_screen_at_the_right_edge() {
    let size = [450.0, 720.0];
    for words in [20, 30] {
        let tip = "x".repeat(words);
        let mut stack = framed(vec![
            grid_list(1, "A", 2, vec![]),
            grid_list(
                2,
                "B",
                8,
                vec![ListRow {
                    tooltip: Some(Tooltip::from(tip.as_str())),
                    ..on_grid("Rifle", 20, gcell(7, 0, 1, 1))
                }],
            ),
        ]);
        let item = cell_labelled(&stack, size, "Rifle").rect;

        stack.hover(
            [
                (item.min[0] + item.max[0]) / 2.0,
                (item.min[1] + item.max[1]) / 2.0,
            ],
            size,
        );
        let paints = stack.tooltips(size, &ten);

        assert_eq!(paints.len(), 1, "{words} characters");
        for paint in &paints {
            assert!(
                paint.panel.min[0] >= 0.0 && paint.panel.max[0] <= size[0],
                "{words} characters: the panel {:?} is on screen",
                paint.panel
            );
            for text in &paint.texts {
                let x = match text.anchor {
                    Anchor::Left => text.offset[0],
                    Anchor::Right => size[0] + text.offset[0],
                    other => panic!("unexpected anchor {other:?}"),
                };
                assert!(
                    (0.0..=size[0]).contains(&x),
                    "{words} characters: the text starts at {x}"
                );
            }
        }
    }
}

#[test]
fn a_frames_wells_stay_inside_it_for_any_height_and_window() {
    for height in [0, 5, 100, 65535] {
        for size in [[1280.0, 720.0], [1280.0, 100.0], [1280.0, 0.0]] {
            let stack = data_framed_by(
                Frame {
                    height,
                    ..Frame::default()
                },
                three_lists(),
            );

            let fills = backing_at(&stack, size);

            let frame = fills[0].rect;
            assert!(frame.max[1] >= frame.min[1], "{height} at {size:?}");
            for well in fills.iter().skip(1).map(|fill| fill.rect) {
                assert!(
                    well.max[1] >= well.min[1] && well.max[0] >= well.min[0],
                    "a well with a negative size: {well:?} ({height} at {size:?})"
                );
                assert!(
                    contains(frame, well),
                    "{well:?} is outside the frame {frame:?} ({height} at {size:?})"
                );
            }
        }
    }
}

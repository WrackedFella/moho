use moho_input::bindings::Input;
use moho_input::key::Key;

use super::{
    ActionTarget, Anchor, Caption, CellPaint, CornerText, Corners, GridCell, GridPos, ItemList,
    ItemLists, ListId, ListLayout, ListRow, PaintRole, PanelPart, Place, Rect, RowAction, RowRef,
    ScreenText, SlotId, SlotPlace, Tooltip,
};
use crate::menu::{MenuEvent, MenuStack};

pub(super) const SIZE: [f32; 2] = [1280.0, 720.0];
pub(super) const COLOR: [u8; 4] = PaintRole::Text.default_color();
pub(super) const FOCUS: [u8; 4] = PaintRole::TextFocused.default_color();

/// A requested move as `(item, from, to)`.
pub(super) type Moved = (u32, ListId, ListId);

pub(super) fn row(
    label: &str,
    count: Option<u32>,
    tooltip: Option<&str>,
    item: u32,
) -> ListRow<u32> {
    ListRow {
        label: label.to_owned(),
        count,
        tooltip: tooltip.map(Tooltip::from),
        compared: None,
        item,
        actions: vec![],
        cell: None,
        slot: None,
        corners: Corners::default(),
        overlay: None,
    }
}

pub(super) fn list(id: u32, title: &str, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
    ItemList {
        id: ListId(id),
        header: title.into(),
        layout: ListLayout::Rows,
        rows,
    }
}

pub(super) fn lists_of(lists: Vec<ItemList<u32>>) -> ItemLists<u32> {
    ItemLists {
        lists,
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    }
}

pub(super) fn with_back(lists: Vec<ItemList<u32>>, back: u32) -> ItemLists<u32> {
    ItemLists {
        lists,
        back: Some(back),
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    }
}

pub(super) fn stack_of(lists: Vec<ItemList<u32>>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(lists_of(lists));
    stack
}

/// Bare rows named `<prefix>00`, `<prefix>01`, ... with items `first`, `first + 1`, ...
pub(super) fn rows_named(prefix: &str, count: usize, first: u32) -> Vec<ListRow<u32>> {
    (0..count)
        .map(|i| row(&format!("{prefix}{i:02}"), None, None, first + i as u32))
        .collect()
}

pub(super) fn press(stack: &mut MenuStack<u32>, key: Key) {
    stack.on_key(Input::Key(key), true, false);
}

pub(super) fn presses(stack: &mut MenuStack<u32>, key: Key, times: usize) {
    for _ in 0..times {
        press(stack, key);
    }
}

/// The move requests since the last call; any other event but a selection change or a press on
/// empty space fails the test.
pub(super) fn moves(stack: &mut MenuStack<u32>) -> Vec<Moved> {
    quiet(stack.take_events())
        .into_iter()
        .map(|event| match event {
            MenuEvent::MoveRequested { item, from, to, .. } => (item, from, to),
            other => panic!("expected only move requests, got {other:?}"),
        })
        .collect()
}

/// `events` without the selection changes and presses on empty space, for tests about what else
/// the player's input did.
pub(super) fn quiet(events: Vec<MenuEvent<u32>>) -> Vec<MenuEvent<u32>> {
    events
        .into_iter()
        .filter(|event| {
            !matches!(
                event,
                MenuEvent::SelectionChanged { .. }
                    | MenuEvent::PressedEmpty { .. }
                    | MenuEvent::CarryChanged { .. }
            )
        })
        .collect()
}

/// The event for `item` of list `list` becoming the selected row.
pub(super) fn selected(item: u32, list: u32) -> MenuEvent<u32> {
    MenuEvent::SelectionChanged {
        selected: Some(RowRef {
            item,
            list: ListId(list),
        }),
    }
}

/// The event for the selection clearing.
pub(super) fn cleared() -> MenuEvent<u32> {
    MenuEvent::SelectionChanged { selected: None }
}

/// The event for `item` of list `list` becoming the carried row.
pub(super) fn carried(item: u32, list: u32) -> MenuEvent<u32> {
    MenuEvent::CarryChanged {
        carried: Some(RowRef {
            item,
            list: ListId(list),
        }),
    }
}

/// The event for the carry ending.
pub(super) fn dropped() -> MenuEvent<u32> {
    MenuEvent::CarryChanged { carried: None }
}

/// The event for a press on the empty space of list `list`, or outside every list for `None`.
pub(super) fn pressed_empty(list: Option<u32>) -> MenuEvent<u32> {
    MenuEvent::PressedEmpty {
        list: list.map(ListId),
    }
}

/// A drag on a window `size` points across: a press at `from`, the pointer moving to `to`, and the
/// button let go there.
pub(super) fn drag_in(stack: &mut MenuStack<u32>, size: [f32; 2], from: [f32; 2], to: [f32; 2]) {
    stack.click(from, size, false);
    stack.hover(to, size);
    stack.left_release(to, size);
}

/// A drag on the 1280 by 720 window.
pub(super) fn drag(stack: &mut MenuStack<u32>, from: [f32; 2], to: [f32; 2]) {
    drag_in(stack, SIZE, from, to);
}

/// Picks up the row under `at` with the keyboard: the pointer focuses it, Enter holds it.
pub(super) fn hold(stack: &mut MenuStack<u32>, at: [f32; 2]) {
    stack.hover(at, SIZE);
    press(stack, Key::Enter);
}

/// The vertical centre of a text, whatever its anchor.
pub(super) fn y_of(text: &ScreenText) -> f32 {
    SIZE[1] / 2.0 + text.offset[1]
}

pub(super) fn find<'a>(texts: &'a [ScreenText], text: &str) -> &'a ScreenText {
    texts
        .iter()
        .find(|t| t.text == text)
        .unwrap_or_else(|| panic!("no text {text:?} among {texts:?}"))
}

pub(super) fn is_shown(texts: &[ScreenText], text: &str) -> bool {
    texts.iter().any(|t| t.text == text)
}

/// Every text of the tooltips shown, in paint order, measured at 10 points a character.
pub(super) fn tip_texts(stack: &MenuStack<u32>) -> Vec<ScreenText> {
    stack
        .tooltips(SIZE, &|text, _| text.chars().count() as f32 * 10.0)
        .into_iter()
        .flat_map(|paint| paint.texts)
        .collect()
}

/// The labels drawn in the focus colour.
pub(super) fn focused(texts: &[ScreenText]) -> Vec<&str> {
    texts
        .iter()
        .filter(|t| t.color == FOCUS)
        .map(|t| t.text.as_str())
        .collect()
}

/// The texts of the held row: those that start with the hold marker.
pub(super) fn marked(stack: &MenuStack<u32>) -> Vec<String> {
    stack
        .texts(SIZE)
        .into_iter()
        .filter(|t| t.text.starts_with("» "))
        .map(|t| t.text)
        .collect()
}

pub(super) fn focused_labels(stack: &MenuStack<u32>) -> String {
    focused(&stack.texts(SIZE)).join(",")
}

/// The centre of row `index` of any list: rows start at the top band, 32 points each.
pub(super) fn row_y(index: usize) -> f32 {
    56.0 + 32.0 * index as f32 + 16.0
}

/// The left edge of list `index` of `of` lists in a window `width` wide: 320 wide, 64 apart,
/// centred on the window.
fn list_left_in(width: f32, index: usize, of: usize) -> f32 {
    let total = 320.0 * of as f32 + 64.0 * (of as f32 - 1.0);
    width / 2.0 - total / 2.0 + 384.0 * index as f32
}

/// A point over the middle of row `row` of list `index` of `of` lists, in a window `width`
/// wide.
pub(super) fn over_in(width: f32, index: usize, of: usize, row: usize) -> [f32; 2] {
    [list_left_in(width, index, of) + 160.0, row_y(row)]
}

pub(super) fn over(index: usize, of: usize, row: usize) -> [f32; 2] {
    over_in(SIZE[0], index, of, row)
}

/// Needs a second row.
pub(super) const LOAD: u32 = 1;
/// Needs nothing else.
pub(super) const UNLOAD: u32 = 2;
pub(super) const LOAD_LABEL: &str = "Load from stack";
pub(super) const PICKING_LOAD_FROM_MAGAZINE: &str = "» Load from stack: Magazine";

pub(super) fn action(label: &str, action: u32, target: ActionTarget<u32>) -> RowAction<u32> {
    RowAction {
        label: label.to_owned(),
        action,
        target,
    }
}

pub(super) fn load() -> RowAction<u32> {
    action(LOAD_LABEL, LOAD, ActionTarget::AnotherRow)
}

pub(super) fn unload() -> RowAction<u32> {
    action("Unload", UNLOAD, ActionTarget::Itself)
}

pub(super) fn acting(mut row: ListRow<u32>, actions: Vec<RowAction<u32>>) -> ListRow<u32> {
    row.actions = actions;
    row
}

pub(super) fn magazine(actions: Vec<RowAction<u32>>) -> ListRow<u32> {
    acting(row("Magazine", Some(2), Some("Holds 30."), 10), actions)
}

pub(super) fn bandage() -> ListRow<u32> {
    row("Bandage", Some(3), None, 11)
}

/// The rig, list 7: the magazine with both actions, then a bandage with none.
pub(super) fn rig(rows: Vec<ListRow<u32>>) -> ItemList<u32> {
    list(7, "Rig", rows)
}

/// The backpack, list 8: rounds with no actions, then a flask that can be unloaded.
pub(super) fn backpack() -> ItemList<u32> {
    list(
        8,
        "Backpack",
        vec![
            row("Rounds", Some(60), None, 20),
            acting(row("Flask", Some(1), Some("Water."), 21), vec![unload()]),
        ],
    )
}

pub(super) fn rig_and_backpack() -> Vec<ItemList<u32>> {
    vec![
        rig(vec![magazine(vec![load(), unload()]), bandage()]),
        backpack(),
    ]
}

pub(super) fn rb_stack() -> MenuStack<u32> {
    stack_of(rig_and_backpack())
}

pub(super) fn action_picked(
    action: u32,
    item: u32,
    list: u32,
    target: Option<(u32, u32)>,
) -> MenuEvent<u32> {
    MenuEvent::ActionPicked {
        action,
        item,
        list: ListId(list),
        target: target.map(|(item, list)| RowRef {
            item,
            list: ListId(list),
        }),
    }
}

/// What of a text the shell decides: its anchor, offset, font size and colour.
pub(super) fn shape(texts: &[ScreenText], text: &str) -> (Anchor, [f32; 2], f32, [u8; 4]) {
    let t = find(texts, text);
    (t.anchor, t.offset, t.size, t.color)
}

/// Points per grid cell on every screen below that fits its grids at the ceiling.
pub(super) const CELL: f32 = 48.0;
/// The top of a grid's first row, under the title band.
pub(super) const TOP: f32 = 56.0;

/// A requested move as `(item, from, to, at)`.
pub(super) type Placed = (u32, ListId, ListId, Option<Place>);

pub(super) fn gcell(column: u16, row: u16, width: u16, height: u16) -> GridCell {
    GridCell {
        at: pos(column, row),
        width,
        height,
    }
}

pub(super) fn pos(column: u16, row: u16) -> GridPos {
    GridPos { column, row }
}

pub(super) fn on_grid(label: &str, item: u32, cell: GridCell) -> ListRow<u32> {
    ListRow {
        cell: Some(cell),
        ..row(label, None, None, item)
    }
}

pub(super) fn grid_list(
    id: u32,
    title: &str,
    width: u16,
    rows: Vec<ListRow<u32>>,
) -> ItemList<u32> {
    ItemList {
        layout: ListLayout::Grid {
            width,
            empty_rows: 1,
        },
        ..list(id, title, rows)
    }
}

pub(super) fn rect(min: [f32; 2], max: [f32; 2]) -> Rect {
    Rect { min, max }
}

/// The box of `cell` on a grid whose left edge is `left`, at `pitch` points a cell, unscrolled.
pub(super) fn box_of(left: f32, pitch: f32, cell: &GridCell) -> Rect {
    let min = [
        left + f32::from(cell.at.column) * pitch,
        TOP + f32::from(cell.at.row) * pitch,
    ];
    rect(
        min,
        [
            min[0] + f32::from(cell.width) * pitch,
            min[1] + f32::from(cell.height) * pitch,
        ],
    )
}

/// A point over the middle of the cell at `column` and `row` of a grid at `left`.
pub(super) fn over_cell(left: f32, pitch: f32, column: u16, row: u16) -> [f32; 2] {
    [
        left + (f32::from(column) + 0.5) * pitch,
        TOP + (f32::from(row) + 0.5) * pitch,
    ]
}

/// The move requests since the last call, with their cells; any other event but a selection change
/// fails the test.
pub(super) fn placements(stack: &mut MenuStack<u32>) -> Vec<Placed> {
    quiet(stack.take_events())
        .into_iter()
        .map(|event| match event {
            MenuEvent::MoveRequested {
                item, from, to, at, ..
            } => (item, from, to, at),
            other => panic!("expected only move requests, got {other:?}"),
        })
        .collect()
}

/// The labels of the boxes drawn in the focus colour; the place marker has none.
pub(super) fn focused_cells(stack: &MenuStack<u32>) -> Vec<String> {
    stack
        .cells(SIZE)
        .into_iter()
        .filter(|cell| cell.color == FOCUS)
        .filter_map(|cell| cell.label)
        .collect()
}

pub(super) fn cell_labels(stack: &MenuStack<u32>) -> Vec<String> {
    stack
        .cells(SIZE)
        .into_iter()
        .filter_map(|cell| cell.label)
        .collect()
}

/// The place marker: the one box with no label.
pub(super) fn marker(stack: &MenuStack<u32>) -> Option<CellPaint> {
    stack
        .cells(SIZE)
        .into_iter()
        .find(|cell| cell.label.is_none())
}

/// The box labelled `label`.
pub(super) fn cell_of(stack: &MenuStack<u32>, label: &str) -> CellPaint {
    stack
        .cells(SIZE)
        .into_iter()
        .find(|cell| cell.label.as_deref() == Some(label))
        .unwrap_or_else(|| panic!("no cell {label:?}"))
}

/// The inventory (list 10, 8 wide) and crate (list 20, 8 wide) grids and the slots rows list
/// (30) at 1280 wide: 16 columns at 48 points, so the lists start at 32, 480 and 928.
pub(super) fn placing_stack() -> MenuStack<u32> {
    stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            ],
        ),
        grid_list(
            20,
            "Crate",
            8,
            vec![on_grid("Bandage", 3, gcell(0, 0, 1, 1))],
        ),
        list(30, "Slots", vec![row("Mag", None, None, 4)]),
    ])
}

/// The labels of the boxes that start with the hold marker.
pub(super) fn marked_cells(stack: &MenuStack<u32>) -> Vec<String> {
    cell_labels(stack)
        .into_iter()
        .filter(|label| label.starts_with("» "))
        .collect()
}

pub(super) fn marker_box(stack: &MenuStack<u32>) -> Option<Rect> {
    marker(stack).map(|marker| marker.rect)
}

pub(super) fn corner_text(text: &str, color: [u8; 4]) -> Option<CornerText> {
    Some(CornerText {
        text: text.to_owned(),
        color,
    })
}

pub(super) fn with_corners(row: ListRow<u32>, corners: Corners) -> ListRow<u32> {
    ListRow { corners, ..row }
}

pub(super) const UNEQUIP: u32 = 3;

pub(super) fn slot_part(
    id: u32,
    (column, row): (u16, u16),
    (width, height): (u16, u16),
    empty: &str,
) -> PanelPart {
    PanelPart::Slot(SlotPlace {
        id: SlotId(id),
        cell: gcell(column, row, width, height),
        empty: empty.to_owned(),
    })
}

pub(super) fn caption_part(
    text: &str,
    (column, row): (u16, u16),
    (width, height): (u16, u16),
) -> PanelPart {
    PanelPart::Caption(Caption {
        text: text.to_owned(),
        cell: gcell(column, row, width, height),
    })
}

pub(super) fn slots_list(
    id: u32,
    title: &str,
    parts: Vec<PanelPart>,
    rows: Vec<ListRow<u32>>,
) -> ItemList<u32> {
    ItemList {
        layout: ListLayout::Slots { parts },
        ..list(id, title, rows)
    }
}

pub(super) fn in_slot(label: &str, item: u32, slot: u32) -> ListRow<u32> {
    ListRow {
        slot: Some(SlotId(slot)),
        ..row(label, None, None, item)
    }
}

pub(super) fn unequip() -> RowAction<u32> {
    action("Unequip", UNEQUIP, ActionTarget::Itself)
}

/// The five slots of a cross, "Armor" in the centre: Helmet 1, Long gun 1 2, Armor 3,
/// Long gun 2 4 and Backpack 5, each one cell.
pub(super) fn gear_parts() -> Vec<PanelPart> {
    vec![
        slot_part(1, (1, 0), (1, 1), "Helmet (empty)"),
        slot_part(2, (0, 1), (1, 1), "Long gun 1 (empty)"),
        slot_part(3, (1, 1), (1, 1), "Armor (empty)"),
        slot_part(4, (2, 1), (1, 1), "Long gun 2 (empty)"),
        slot_part(5, (1, 2), (1, 1), "Backpack (empty)"),
    ]
}

/// The inventory grid (list 10, 8 wide: Rifle 1 and Medkit 2) beside the gear panel (list 40,
/// three cells wide) holding `rows`. Eleven columns at 48 points: the lists start at 344 and
/// 792.
pub(super) fn gear_stack_with(rows: Vec<ListRow<u32>>) -> MenuStack<u32> {
    stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            ],
        ),
        slots_list(40, "Gear", gear_parts(), rows),
    ])
}

/// The gear screen with the caption "Magazines" over the cross's top-left corner (cell 0, 0), a
/// gap between slots, and a vest in the Armor slot.
pub(super) fn captioned_gear_stack() -> MenuStack<u32> {
    let mut parts = gear_parts();
    parts.push(caption_part("Magazines", (0, 0), (1, 1)));
    stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            ],
        ),
        slots_list(40, "Gear", parts, vec![in_slot("Vest", 10, 3)]),
    ])
}

/// The gear screen with a vest in the Armor slot.
pub(super) fn gear_stack() -> MenuStack<u32> {
    gear_stack_with(vec![in_slot("Vest", 10, 3)])
}

pub(super) const GEAR_SLOTS_LEFT: f32 = 792.0;

/// A point over the middle of the gear panel's cell at `column` and `row`.
pub(super) fn over_slot(column: u16, row: u16) -> [f32; 2] {
    over_cell(GEAR_SLOTS_LEFT, CELL, column, row)
}

/// The labels and rectangles of the boxes drawn, in order.
pub(super) fn boxes(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<(String, Rect)> {
    stack
        .cells(size)
        .into_iter()
        .map(|cell| (cell.label.unwrap_or_default(), cell.rect))
        .collect()
}

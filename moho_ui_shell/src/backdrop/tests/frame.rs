use moho_input::bindings::Input;
use moho_input::key::Key;

use super::*;
use crate::lists::{
    ActionTarget, Frame, GridCell, GridPos, ItemList, ItemLists, ListId, ListLayout, ListRow,
    RowAction,
};
use crate::tooltip::Fill;

const SIZE: [f32; 2] = [1280.0, 720.0];

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn grid_item(label: &str, item: u32, column: u16) -> ListRow<u32> {
    ListRow {
        cell: Some(GridCell {
            at: GridPos { column, row: 0 },
            width: 1,
            height: 1,
        }),
        ..ListRow::new(label, item)
    }
}

fn list(id: u32, title: &str, layout: ListLayout, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
    ItemList {
        id: ListId(id),
        header: title.into(),
        layout,
        rows,
    }
}

fn screen_of(lists: Vec<ItemList<u32>>, frame: Option<Frame>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        lists,
        frame,
        ..ItemLists::default()
    });
    stack
}

/// Paints everything the host paints of `stack` on a window of `SIZE`.
fn painted(stack: &MenuStack<u32>) -> (Vec<egui::Shape>, Option<Vec<Fill>>) {
    let backing = stack.backing(SIZE);
    let (shapes, _) = shapes_of(screen(SIZE[0], SIZE[1]), |ctx| {
        paint_layers(
            ctx,
            stack.palette(),
            &Layers {
                texts: &stack.texts(SIZE),
                rows: &stack.visible_rows(SIZE),
                selection: None,
                backing: backing.as_deref(),
                headers: &[],
                cells: &stack.cells(SIZE),
                greyed: &[],
                tooltips: &stack.tooltips(SIZE, &ten),
                bar: &[],
            },
        );
    });
    (shapes, backing)
}

fn first_stroke(shapes: &[egui::Shape], rect: Rect) -> usize {
    shapes
        .iter()
        .position(|shape| stroked(shape).is_some_and(|(found, ..)| found == egui_rect(rect)))
        .unwrap_or_else(|| panic!("no stroke at {rect:?} in {shapes:?}"))
}

#[test]
fn a_framed_action_list_paints_its_panel_over_the_cells() {
    const ACTION_FILL: [u8; 4] = [7, 8, 9, 255];
    let rifle = ListRow {
        actions: vec![RowAction {
            label: "Unload".to_owned(),
            action: 1,
            target: ActionTarget::Itself,
        }],
        ..grid_item("Rifle", 1, 0)
    };
    let mut stack = screen_of(
        vec![list(
            1,
            "Pack",
            ListLayout::Grid {
                width: 8,
                empty_rows: 1,
            },
            vec![rifle, grid_item("Medkit", 2, 1), grid_item("Plank", 3, 2)],
        )],
        Some(Frame::default()),
    );
    stack.palette_mut().set(PaintRole::ActionPanel, ACTION_FILL);
    stack.on_key(Input::Key(Key::Space), true, false);

    let tips = stack.tooltips(SIZE, &ten);
    let cells = stack.cells(SIZE);
    let (shapes, _) = painted(&stack);

    assert_eq!(tips.len(), 1, "the action list is a popup: {tips:?}");
    assert_eq!(tips[0].role, PaintRole::ActionPanel);
    let panels = fills_of(&shapes, ACTION_FILL);
    assert_eq!(panels.len(), 1, "{shapes:?}");
    assert_eq!(panels[0].1, egui_rect(tips[0].panel));
    assert!(
        cells
            .iter()
            .any(|cell| egui_rect(cell.rect).intersects(panels[0].1)),
        "the panel is over some of the cells: {cells:?}"
    );
    assert_eq!(cells.len(), 3);
    for cell in &cells {
        assert!(
            first_stroke(&shapes, cell.rect) < panels[0].0,
            "{:?} is painted under the panel",
            cell.label
        );
    }
    let text = shapes
        .iter()
        .position(|shape| text_string(shape) == Some("Unload"))
        .expect("the action's text is painted");
    assert!(panels[0].0 < text, "the text is on the panel");
}

#[test]
fn the_frame_and_wells_fill_in_their_roles_and_replace_the_panel() {
    const FRAME: [u8; 4] = [1, 2, 3, 255];
    const WELL: [u8; 4] = [4, 5, 6, 255];
    const PANEL: [u8; 4] = [8, 9, 10, 250];
    let lists = || {
        vec![
            list(
                1,
                "Rig",
                ListLayout::Rows,
                vec![ListRow::new("Magazine", 1)],
            ),
            list(
                2,
                "Pack",
                ListLayout::Grid {
                    width: 4,
                    empty_rows: 1,
                },
                vec![grid_item("Medkit", 2, 0)],
            ),
        ]
    };
    let mut framed = screen_of(lists(), Some(Frame::default()));
    let mut strip = screen_of(lists(), None);
    for stack in [&mut framed, &mut strip] {
        stack.palette_mut().set(PaintRole::Frame, FRAME);
        stack.palette_mut().set(PaintRole::Well, WELL);
        stack.palette_mut().set(PaintRole::Panel, PANEL);
    }

    let (shapes, backing) = painted(&framed);
    let (strip_shapes, strip_backing) = painted(&strip);

    let backing = backing.expect("a framed screen has a backing");
    assert_eq!(
        backing.iter().map(|fill| fill.color).collect::<Vec<_>>(),
        [FRAME, WELL, WELL],
        "the frame, then a well for each list"
    );
    let frame = fills_of(&shapes, FRAME);
    let wells = fills_of(&shapes, WELL);
    assert_eq!(frame.len(), 1, "{shapes:?}");
    assert_eq!(frame[0].1, egui_rect(backing[0].rect));
    assert_eq!(wells.len(), 2, "{shapes:?}");
    assert_eq!(wells[0].1, egui_rect(backing[1].rect));
    assert_eq!(wells[1].1, egui_rect(backing[2].rect));
    assert_eq!(
        fills_of(&shapes, PANEL),
        [],
        "the frame replaces the panel round the rows"
    );
    let cell = first_stroke(
        &shapes,
        framed
            .cells(SIZE)
            .first()
            .expect("the grid's item is drawn")
            .rect,
    );
    let text = shapes
        .iter()
        .position(|shape| text_string(shape) == Some("Magazine"))
        .expect("the row's text is painted");
    assert!(
        0 < frame[0].0 && frame[0].0 < wells[0].0 && wells[0].0 < wells[1].0,
        "the dim, the frame, then each well: {frame:?} {wells:?}"
    );
    assert!(
        wells[1].0 < cell && wells[1].0 < text,
        "the lists are over the wells"
    );
    assert_eq!(strip_backing, None, "a strip has no backing");
    assert_eq!(
        fills_of(&strip_shapes, PANEL).len(),
        1,
        "a strip keeps its panel"
    );
    assert_eq!(fills_of(&strip_shapes, FRAME), []);
    assert_eq!(fills_of(&strip_shapes, WELL), []);
}

#[test]
fn the_frame_roles_default_to_their_colours() {
    let palette = Palette::default();

    assert_eq!(palette.color(PaintRole::Frame), [34, 36, 46, 245]);
    assert_eq!(palette.color(PaintRole::Well), [14, 14, 20, 255]);
    assert_eq!(
        palette.color(PaintRole::ActionPanel),
        palette.color(PaintRole::Panel)
    );
}

/// The roles a text on a well can be drawn in.
const WELL_TEXT_ROLES: [PaintRole; 9] = [
    PaintRole::Text,
    PaintRole::TextFocused,
    PaintRole::TextWarning,
    PaintRole::Cell,
    PaintRole::CellFocused,
    PaintRole::Slot,
    PaintRole::SlotFocused,
    PaintRole::SlotEmptyText,
    PaintRole::SlotCaption,
];

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(linear: [f32; 3]) -> f32 {
    0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
}

/// The contrast of an opaque text colour over a grey scene (sRGB value `grey`) under the dim, the
/// frame, the well and, when `selected`, the selection fill, with the layers blended in linear
/// space or in gamma space.
fn contrast_on_a_well(text: [u8; 4], grey: f32, selected: bool, linear_blend: bool) -> f32 {
    let space = |c: f32| if linear_blend { to_linear(c) } else { c };
    let mut shown = [space(grey); 3];
    let mut layers = vec![PaintRole::Dim, PaintRole::Frame, PaintRole::Well];
    if selected {
        layers.push(PaintRole::Selection);
    }
    for layer in layers {
        let [r, g, b, a] = default_fill(layer).to_srgba_unmultiplied();
        let alpha = f32::from(a) / 255.0;
        for (acc, c) in shown.iter_mut().zip([r, g, b]) {
            *acc = space(f32::from(c) / 255.0) * alpha + *acc * (1.0 - alpha);
        }
    }
    let background = luminance(shown.map(|c| if linear_blend { c } else { to_linear(c) }));
    let [r, g, b, _] = text;
    let foreground = luminance([r, g, b].map(|c| to_linear(f32::from(c) / 255.0)));
    let (hi, lo) = if foreground > background {
        (foreground, background)
    } else {
        (background, foreground)
    };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn text_roles_are_readable_on_a_well() {
    assert_eq!(
        PaintRole::Well.default_color()[3],
        255,
        "a well is opaque, so the scene never shows through it"
    );
    for grey in [0.0, 0.25, 0.5, 0.75, 1.0] {
        for role in WELL_TEXT_ROLES {
            for linear_blend in [true, false] {
                let ratio = contrast_on_a_well(role.default_color(), grey, false, linear_blend);
                assert!(
                    ratio >= 4.5,
                    "{role:?} on a well over grey {grey} (linear blend {linear_blend}) is {ratio}:1"
                );
            }
        }
        for role in [
            PaintRole::Text,
            PaintRole::TextFocused,
            PaintRole::Cell,
            PaintRole::CellFocused,
            PaintRole::Slot,
            PaintRole::SlotFocused,
            PaintRole::SlotCaption,
        ] {
            for linear_blend in [true, false] {
                let ratio = contrast_on_a_well(role.default_color(), grey, true, linear_blend);
                assert!(
                    ratio >= 4.5,
                    "{role:?} on a selected item in a well over grey {grey} is {ratio}:1"
                );
            }
        }
    }
}

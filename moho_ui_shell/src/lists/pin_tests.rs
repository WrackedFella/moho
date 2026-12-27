//! The tooltip a game pins beside one row of a lists screen: where it shows, what it hides, how it
//! follows its item and what the pointer does over it.

use moho_input::key::Key;
use proptest::prelude::{any, prop, prop_assert, prop_assert_eq, proptest};

use super::fixtures::{
    CELL, SIZE, TOP, acting, focused_labels, gcell, grid_list, list, lists_of, marked, moves,
    on_grid, over, over_cell, press, quiet, row, row_y, rows_named, selected, stack_of, unload,
    y_of,
};
use super::fixtures::{gear_parts, in_slot, slots_list};
use super::{ListId, ListRow, Pin, Popup, RowRef};
use crate::menu::MenuStack;
use crate::paint_role::PaintRole;
use crate::text::Anchor;
use crate::tooltip::{Compared, Tooltip, TooltipPaint, TooltipPart};

const TEXT: [u8; 4] = PaintRole::TooltipText.default_color();
const CAPTION: [u8; 4] = PaintRole::TooltipCaption.default_color();

/// A fixed-advance stand-in for the shell's text measure: 10 points a character.
fn ten(text: &str, _size: f32) -> f32 {
    text.chars().count() as f32 * 10.0
}

fn paints(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
    stack.tooltips(SIZE, &ten)
}

fn lines(paint: &TooltipPaint) -> Vec<String> {
    paint.texts.iter().map(|text| text.text.clone()).collect()
}

/// The lines of every tooltip drawn, in paint order.
fn shown(stack: &MenuStack<u32>) -> Vec<Vec<String>> {
    paints(stack).iter().map(lines).collect()
}

fn lines_of(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

fn pin(item: u32, list: u32, caption: Option<&str>, text: &str) -> Pin<u32> {
    Pin {
        at: RowRef {
            item,
            list: ListId(list),
        },
        caption: caption.map(str::to_owned),
        tooltip: text.into(),
    }
}

/// The pin on Rifle captioned "Details".
fn details() -> Pin<u32> {
    pin(1, 1, Some("Details"), "Pinned note")
}

fn details_lines() -> Vec<String> {
    lines_of(&["Details", "Pinned note"])
}

/// A pin on Rifle wide enough that it cannot sit left of the first list and so covers the second.
fn wide() -> Pin<u32> {
    pin(1, 1, None, &"x".repeat(40))
}

fn versus(caption: &str, tip: &str) -> Option<Compared> {
    Some(Compared {
        caption: caption.to_owned(),
        tooltip: tip.into(),
    })
}

fn rifle() -> ListRow<u32> {
    ListRow {
        compared: versus("Worn", "Pistol"),
        ..acting(row("Rifle", None, Some("Semi-auto."), 1), vec![unload()])
    }
}

fn medkit() -> ListRow<u32> {
    acting(row("Medkit", None, Some("Heals."), 2), vec![unload()])
}

fn stone() -> ListRow<u32> {
    acting(row("Stone", None, None, 5), vec![unload()])
}

fn answer(first: Vec<ListRow<u32>>, second: Vec<ListRow<u32>>) -> super::ItemLists<u32> {
    lists_of(vec![list(1, "Carried", first), list(2, "Crate", second)])
}

/// "Carried" (list 1: Rifle with a tooltip and a compared one, Medkit with a tooltip) beside
/// "Crate" (list 2: Stone); every row has an action. The focus starts on Rifle.
fn carried_and_crate_data() -> super::ItemLists<u32> {
    answer(vec![rifle(), medkit()], vec![stone()])
}

fn carried_and_crate() -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(carried_and_crate_data());
    stack
}

/// Where the first line of a tooltip beside the first list's row `row` sits.
fn left_of_first(row: usize) -> (Anchor, [f32; 2]) {
    (Anchor::Right, [288.0 - 16.0 - SIZE[0], row_y(row) - 360.0])
}

#[test]
fn a_pin_captioned_details_stays_beside_its_row_as_focus_moves() {
    let mut stack = carried_and_crate();

    stack.pin_tooltip(details());
    let pinned = paints(&stack);
    stack.hover(over(0, 2, 1), SIZE);
    let on_medkit = paints(&stack);
    press(&mut stack, Key::ArrowRight);
    let on_stone = paints(&stack);
    press(&mut stack, Key::ArrowLeft);
    let back_on_medkit = paints(&stack);
    press(&mut stack, Key::ArrowUp);
    let on_rifle = paints(&stack);

    assert_eq!(pinned.len(), 1, "only the pin: {pinned:?}");
    assert_eq!(lines(&pinned[0]), details_lines());
    let (anchor, offset) = left_of_first(0);
    assert_eq!(
        (pinned[0].texts[0].anchor, pinned[0].texts[0].offset),
        (anchor, offset),
        "beside Rifle, its caption level with the row"
    );
    assert_eq!(pinned[0].texts[0].color, CAPTION, "the caption heads it");
    assert_eq!(pinned[0].texts[1].color, TEXT);
    assert_eq!(pinned[0].role, PaintRole::PinnedPanel);
    for (what, now) in [
        ("hover", on_medkit),
        ("arrow right", on_stone),
        ("arrow left", back_on_medkit),
        ("arrow up", on_rifle),
    ] {
        assert_eq!(now, pinned, "after {what}");
    }
    assert_eq!(stack.popup(), Some(Popup::Pinned));
}

#[test]
fn a_pin_without_a_caption_draws_only_its_own_lines() {
    let mut stack = carried_and_crate();

    stack.pin_tooltip(pin(1, 1, None, "Pinned note"));
    let drawn = paints(&stack);

    assert_eq!(drawn.len(), 1);
    assert_eq!(lines(&drawn[0]), lines_of(&["Pinned note"]));
    assert_eq!(drawn[0].texts[0].color, TEXT);
}

#[test]
fn while_a_pin_shows_hovering_a_row_with_a_tooltip_draws_only_the_pin() {
    let tipped = |label: &str, item: u32, cell, tip: &str| ListRow {
        tooltip: Some(tip.into()),
        ..on_grid(label, item, cell)
    };
    let mut grid = stack_of(vec![
        grid_list(
            1,
            "Inventory",
            8,
            vec![
                tipped("Rifle", 1, gcell(0, 0, 2, 1), "Semi-auto."),
                tipped("Medkit", 2, gcell(3, 0, 1, 1), "Heals."),
            ],
        ),
        grid_list(2, "Crate", 8, vec![]),
    ]);
    let mut rows = carried_and_crate();

    rows.pin_tooltip(details());
    rows.hover(over(0, 2, 1), SIZE);
    let on_medkit_row = shown(&rows);
    grid.pin_tooltip(pin(1, 1, Some("Details"), "Pinned note"));
    grid.hover(over_cell(224.0, CELL, 3, 0), SIZE);
    let on_medkit_cell = paints(&grid);

    assert_eq!(on_medkit_row, [details_lines()]);
    assert_eq!(on_medkit_cell.len(), 1, "{on_medkit_cell:?}");
    assert_eq!(lines(&on_medkit_cell[0]), details_lines());
    let first = &on_medkit_cell[0].texts[0];
    assert_eq!(
        (first.anchor, first.offset[0]),
        (Anchor::Right, 224.0 - 16.0 - SIZE[0]),
        "beside the pinned item's box, left of the first grid"
    );
    assert!(
        (TOP..=TOP + CELL).contains(&y_of(first)),
        "level with the item's box: {}",
        y_of(first)
    );
}

#[test]
fn set_lists_without_the_pinned_item_drops_the_pin() {
    let mut stack = carried_and_crate();
    stack.pin_tooltip(details());
    let before = stack.popup();

    stack.set_lists(answer(vec![medkit()], vec![stone()]));
    let dropped = (stack.popup(), shown(&stack));
    stack.set_lists(carried_and_crate_data());
    let returned = (stack.popup(), shown(&stack));

    assert_eq!(before, Some(Popup::Pinned));
    assert_eq!(
        dropped,
        (None, vec![lines_of(&["Heals."])]),
        "the focused Medkit's own tooltip shows again"
    );
    assert_eq!(
        returned,
        (
            Some(Popup::Compared),
            vec![lines_of(&["Semi-auto."]), lines_of(&["Worn", "Pistol"])]
        ),
        "a pin that went does not come back with its item"
    );
}

#[test]
fn set_lists_with_the_pinned_item_at_another_index_moves_the_pin_beside_it() {
    let mut stack = carried_and_crate();
    stack.pin_tooltip(details());
    let before = paints(&stack);

    stack.set_lists(answer(vec![medkit(), rifle()], vec![stone()]));
    let after = paints(&stack);

    assert_eq!(before[0].texts[0].offset, left_of_first(0).1);
    assert_eq!(after.len(), 1, "{after:?}");
    assert_eq!(lines(&after[0]), details_lines());
    assert_eq!(
        (after[0].texts[0].anchor, after[0].texts[0].offset),
        left_of_first(1),
        "beside Rifle at its new place"
    );
    assert_eq!(stack.popup(), Some(Popup::Pinned));
}

#[test]
fn set_lists_with_the_pinned_item_only_in_another_list_drops_the_pin() {
    let mut stack = carried_and_crate();
    stack.pin_tooltip(details());
    let before = stack.popup();

    stack.set_lists(answer(vec![medkit()], vec![stone(), rifle()]));

    assert_eq!(before, Some(Popup::Pinned));
    assert_eq!(stack.popup(), None);
    assert_eq!(shown(&stack), [lines_of(&["Heals."])]);
}

#[test]
fn hidden_focused_tooltips_stay_hidden_until_the_focus_moves_then_show_again() {
    let mut stack = carried_and_crate();
    let both = vec![lines_of(&["Semi-auto."]), lines_of(&["Worn", "Pistol"])];

    let showing = shown(&stack);
    stack.hide_focused_tooltips();
    let hidden = shown(&stack);
    stack.hover(over(0, 2, 0), SIZE);
    let hovered_the_same_row = shown(&stack);
    stack.set_lists(carried_and_crate_data());
    let answered_with_the_same_rows = shown(&stack);
    press(&mut stack, Key::ArrowDown);
    let on_medkit = shown(&stack);
    press(&mut stack, Key::ArrowUp);
    let back_on_rifle = shown(&stack);

    assert_eq!(showing, both, "before the game hides them");
    assert_eq!(hidden, Vec::<Vec<String>>::new(), "both are hidden");
    assert_eq!(hovered_the_same_row, hidden);
    assert_eq!(answered_with_the_same_rows, hidden);
    assert_eq!(on_medkit, [lines_of(&["Heals."])], "Medkit's own shows");
    assert_eq!(back_on_rifle, both, "moving away and back shows them again");
}

#[test]
fn hiding_the_focused_tooltips_does_not_hide_the_next_rows_by_pointer() {
    let mut stack = carried_and_crate();

    stack.hide_focused_tooltips();
    stack.hover(over(0, 2, 1), SIZE);

    assert_eq!(shown(&stack), [lines_of(&["Heals."])]);
}

#[test]
fn popup_reads_pinned_compared_or_none() {
    let pinned = {
        let mut stack = carried_and_crate();
        stack.pin_tooltip(details());
        stack
    };
    let compared = carried_and_crate();
    let only_its_tooltip = {
        let mut stack = carried_and_crate();
        press(&mut stack, Key::ArrowDown);
        stack
    };
    let hidden = {
        let mut stack = carried_and_crate();
        stack.hide_focused_tooltips();
        stack
    };
    let cases = [
        ("a tooltip is pinned", pinned, Some(Popup::Pinned)),
        (
            "Rifle is focused with a compared tooltip",
            compared,
            Some(Popup::Compared),
        ),
        ("Rifle's tooltip only", only_its_tooltip, None),
        ("the compared tooltip was hidden", hidden, None),
    ];

    for (state, stack, showing) in cases {
        assert_eq!(stack.popup(), showing, "{state}");
    }
}

#[test]
fn an_open_action_list_hides_the_pin_reads_no_popup_and_closing_it_shows_the_pin() {
    let mut stack = carried_and_crate();
    stack.pin_tooltip(details());
    let closed = (shown(&stack), stack.popup());
    let mut opened = Vec::new();

    for step in [None, Some(Key::ArrowDown)] {
        if let Some(key) = step {
            press(&mut stack, key);
        }
        press(&mut stack, Key::Space);
        let texts = stack.texts(SIZE);
        opened.push((
            shown(&stack),
            stack.popup(),
            texts.iter().any(|text| text.text == "Unload"),
        ));
        press(&mut stack, Key::Escape);
        opened.push((shown(&stack), stack.popup(), false));
    }

    let covered = (Vec::<Vec<String>>::new(), None, true);
    let shows_again = (closed.0.clone(), closed.1, false);
    assert_eq!(closed, ([details_lines()].to_vec(), Some(Popup::Pinned)));
    assert_eq!(
        opened,
        [covered.clone(), shows_again.clone(), covered, shows_again],
        "the action list of either row covers the pin, and closing it shows the pin again"
    );
}

#[test]
fn a_pin_set_while_the_action_list_is_open_shows_when_it_closes() {
    let mut stack = carried_and_crate();
    press(&mut stack, Key::Space);

    stack.pin_tooltip(details());
    let open = (shown(&stack), stack.popup());
    press(&mut stack, Key::Escape);
    let closed = (shown(&stack), stack.popup());

    assert_eq!(open, (Vec::<Vec<String>>::new(), None));
    assert_eq!(closed, (vec![details_lines()], Some(Popup::Pinned)));
}

#[test]
fn unpinning_shows_the_focused_rows_tooltips_unless_hidden() {
    let mut stack = carried_and_crate();
    let both = vec![lines_of(&["Semi-auto."]), lines_of(&["Worn", "Pistol"])];

    stack.pin_tooltip(details());
    let pinned = (shown(&stack), stack.popup());
    stack.unpin_tooltip();
    let unpinned = (shown(&stack), stack.popup());
    stack.hide_focused_tooltips();
    stack.pin_tooltip(details());
    stack.unpin_tooltip();
    let unpinned_while_hidden = (shown(&stack), stack.popup());

    assert_eq!(pinned, (vec![details_lines()], Some(Popup::Pinned)));
    assert_eq!(unpinned, (both, Some(Popup::Compared)));
    assert_eq!(unpinned_while_hidden, (Vec::<Vec<String>>::new(), None));
}

#[test]
fn a_pin_whose_row_is_scrolled_out_sits_at_its_lists_nearest_edge() {
    let mut stack = stack_of(vec![
        list(1, "Long", rows_named("r", 40, 1)),
        list(2, "Other", vec![]),
    ]);
    let first_line = |stack: &MenuStack<u32>| {
        let drawn = paints(stack);
        assert_eq!(drawn.len(), 1, "the pin is drawn: {drawn:?}");
        (
            drawn[0].texts[0].anchor,
            y_of(&drawn[0].texts[0]),
            drawn[0].panel,
        )
    };

    stack.pin_tooltip(pin(31, 1, None, "Below"));
    let below = first_line(&stack);
    stack.pin_tooltip(pin(3, 1, None, "Above"));
    stack.scroll(5.0, [0.0, 0.0], SIZE);
    let above = first_line(&stack);

    assert_eq!(below.0, Anchor::Right);
    assert!(
        (below.1 - (720.0 - 56.0 - 16.0)).abs() < 1e-3,
        "level with the last row of the list's band: {}",
        below.1
    );
    assert!(
        (above.1 - (56.0 + 16.0)).abs() < 1e-3,
        "level with the first row of the list's band: {}",
        above.1
    );
    assert!(above.2.min[1] >= 0.0 && below.2.max[1] <= SIZE[1]);
}

#[test]
fn a_press_right_press_or_hover_on_the_painted_pin_changes_nothing_beneath() {
    let on_stone = over(1, 2, 0);
    let mut control = carried_and_crate();
    let mut stack = carried_and_crate();
    stack.pin_tooltip(wide());
    let pin_panel = paints(&stack)[0].panel;

    control.hover(on_stone, SIZE);
    let control_focus = focused_labels(&control);
    stack.hover(on_stone, SIZE);
    let hovered = focused_labels(&stack);
    stack.click(on_stone, SIZE, false);
    let pressed = (
        quiet(stack.take_events()),
        stack.lists_pressing(),
        focused_labels(&stack),
    );
    stack.right_click(on_stone, SIZE);
    let right_pressed = (
        stack.texts(SIZE).iter().any(|text| text.text == "Unload"),
        quiet(stack.take_events()),
    );
    stack.click(over(0, 2, 1), SIZE, false);
    let beside_it = stack.take_events();

    assert!(
        pin_panel.min[0] < on_stone[0]
            && on_stone[0] < pin_panel.max[0]
            && pin_panel.min[1] < on_stone[1]
            && on_stone[1] < pin_panel.max[1],
        "the pin covers Stone: {pin_panel:?}"
    );
    assert_eq!(
        control_focus, "Stone",
        "without the pin the hover focuses it"
    );
    assert_eq!(hovered, "Rifle", "a hover on the pin keeps the focus");
    assert_eq!(pressed, (vec![], false, "Rifle".to_owned()));
    assert_eq!(right_pressed, (false, vec![]), "no action list opens");
    assert_eq!(
        beside_it,
        [selected(2, 1)],
        "a press off the pin still reaches its row"
    );
}

#[test]
fn a_drag_released_on_the_pin_lets_go() {
    let on_stone = over(1, 2, 0);
    let mut control = carried_and_crate();
    let mut stack = carried_and_crate();
    stack.pin_tooltip(wide());
    paints(&stack);

    control.click(over(0, 2, 1), SIZE, false);
    control.hover(over(0, 2, 0), SIZE);
    control.hover(on_stone, SIZE);
    control.left_release(on_stone, SIZE);
    let control_moves = moves(&mut control);
    stack.click(over(0, 2, 1), SIZE, false);
    stack.hover(over(0, 2, 0), SIZE);
    let dragging = stack.lists_holding();
    stack.hover(on_stone, SIZE);
    stack.left_release(on_stone, SIZE);
    let after = (moves(&mut stack), marked(&stack), stack.lists_holding());

    assert_eq!(
        control_moves,
        [(2, ListId(1), ListId(2))],
        "without the pin the release places the row"
    );
    assert!(dragging, "the drag began off the pin");
    assert_eq!(after, (vec![], Vec::<String>::new(), false));
}

#[test]
fn an_unpainted_pin_takes_no_pointer() {
    let on_stone = over(1, 2, 0);
    let mut stack = carried_and_crate();

    stack.pin_tooltip(wide());
    let popup = stack.popup();
    stack.hover(on_stone, SIZE);
    let before_paint = focused_labels(&stack);
    stack.hover(over(0, 2, 0), SIZE);
    paints(&stack);
    stack.hover(on_stone, SIZE);
    let after_paint = focused_labels(&stack);

    assert_eq!(popup, Some(Popup::Pinned));
    assert_eq!(
        before_paint, "Stone",
        "no painted panel, nothing in the way"
    );
    assert_eq!(after_paint, "Rifle", "once painted, the pin is in the way");
}

#[test]
fn hidden_tooltips_stay_hidden_when_set_lists_answers_with_identical_lists() {
    let mut stack = carried_and_crate();

    stack.hide_focused_tooltips();
    stack.set_lists(carried_and_crate_data());

    assert_eq!(shown(&stack), Vec::<Vec<String>>::new());
    assert_eq!(stack.popup(), None);
}

#[test]
fn hiding_on_an_empty_focused_list_leaves_nothing_hidden_when_it_gets_rows() {
    let mut stack = MenuStack::new();
    stack.push_lists(answer(vec![], vec![stone()]));

    stack.hide_focused_tooltips();
    stack.set_lists(carried_and_crate_data());

    assert_eq!(
        shown(&stack),
        [lines_of(&["Semi-auto."]), lines_of(&["Worn", "Pistol"])]
    );
    assert_eq!(stack.popup(), Some(Popup::Compared));
}

#[test]
fn a_stale_pin_rect_does_not_swallow_pointer_input_while_an_action_list_is_open() {
    let on_stone = over(1, 2, 0);
    let opened = || {
        let mut stack = carried_and_crate();
        stack.pin_tooltip(wide());
        paints(&stack);
        press(&mut stack, Key::Space);
        stack
    };
    let unload_shown =
        |stack: &MenuStack<u32>| stack.texts(SIZE).iter().any(|text| text.text == "Unload");

    let mut clicked = opened();
    let open_before = unload_shown(&clicked);
    clicked.click(on_stone, SIZE, false);
    let after_click = (unload_shown(&clicked), quiet(clicked.take_events()));
    let mut right_clicked = opened();
    right_clicked.right_click(on_stone, SIZE);
    let after_right_click = unload_shown(&right_clicked);
    let mut hovered = opened();
    hovered.hover(on_stone, SIZE);
    let after_hover = (unload_shown(&hovered), hovered.popup());
    paints(&clicked);
    clicked.hover(on_stone, SIZE);
    let blocked_again = focused_labels(&clicked);
    clicked.click(on_stone, SIZE, false);
    let events_again = quiet(clicked.take_events());

    assert!(open_before, "the action list opened by key");
    assert_eq!(after_click, (false, vec![]), "the click closes the list");
    assert!(!after_right_click, "the right click closes the list");
    assert_eq!(after_hover, (true, None), "a hover does not close it");
    assert_eq!(blocked_again, "Rifle", "the repainted pin blocks again");
    assert_eq!(events_again, []);
}

#[test]
fn a_pin_on_a_grid_row_without_a_cell_does_not_count_and_hides_nothing() {
    let mut stack = stack_of(vec![
        grid_list(
            1,
            "Inventory",
            8,
            vec![
                ListRow {
                    tooltip: Some("Semi-auto.".into()),
                    ..on_grid("Rifle", 1, gcell(0, 0, 2, 1))
                },
                row("Medkit", None, Some("Heals."), 2),
            ],
        ),
        grid_list(2, "Crate", 8, vec![]),
    ]);

    stack.pin_tooltip(pin(2, 1, Some("Details"), "Pinned note"));

    assert_eq!(stack.popup(), None);
    assert_eq!(shown(&stack), [lines_of(&["Semi-auto."])]);
}

#[test]
fn a_pin_on_a_slots_row_without_a_known_slot_does_not_count_and_hides_nothing() {
    for gadget in [
        row("Gadget", None, Some("Odd."), 9),
        in_slot("Gadget", 9, 99),
    ] {
        let mut stack = stack_of(vec![
            list(
                1,
                "Carried",
                vec![row("Rifle", None, Some("Semi-auto."), 1)],
            ),
            slots_list(2, "Gear", gear_parts(), vec![gadget]),
        ]);

        stack.pin_tooltip(pin(9, 2, None, "Pinned note"));

        assert_eq!(stack.popup(), None);
        assert_eq!(shown(&stack), [lines_of(&["Semi-auto."])]);
    }
}

proptest! {
    #[test]
    fn a_pin_beside_the_leftmost_or_rightmost_list_is_inside_the_window(
        grid in any::<bool>(),
        rightmost in any::<bool>(),
        at in 0usize..16,
        widths in prop::collection::vec(1usize..=40, 1..=4),
    ) {
        let rows_of = |list: u32| -> Vec<ListRow<u32>> {
            (0..16usize)
                .map(|i| {
                    let item = list * 100 + i as u32 + 1;
                    let label = format!("r{i:02}");
                    if grid {
                        on_grid(&label, item, gcell((i % 8) as u16, (i / 8) as u16, 1, 1))
                    } else {
                        row(&label, None, None, item)
                    }
                })
                .collect()
        };
        let lists = if grid {
            vec![
                grid_list(1, "Left", 8, rows_of(1)),
                grid_list(2, "Right", 8, rows_of(2)),
            ]
        } else {
            vec![list(1, "Left", rows_of(1)), list(2, "Right", rows_of(2))]
        };
        let which = if rightmost { 2 } else { 1 };
        let tooltip = Tooltip {
            parts: widths
                .iter()
                .map(|width| TooltipPart::Text("x".repeat(*width)))
                .collect(),
        };
        let mut stack = stack_of(lists);

        stack.pin_tooltip(Pin {
            at: RowRef { item: which * 100 + at as u32 + 1, list: ListId(which) },
            caption: None,
            tooltip,
        });
        let drawn = paints(&stack);

        prop_assert_eq!(drawn.len(), 1);
        let panel = drawn[0].panel;
        prop_assert!(
            panel.min[0] >= 0.0
                && panel.min[1] >= 0.0
                && panel.max[0] <= SIZE[0]
                && panel.max[1] <= SIZE[1],
            "{:?} is outside the window",
            panel
        );
    }
}

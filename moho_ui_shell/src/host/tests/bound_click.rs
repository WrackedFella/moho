//! A click with a bound modifier held, as the window's input reaches it: the double-click clock
//! and the modifiers the shell can no longer see let go.

use crate::key_bar::KeyBarEntry;
use crate::lists::RowRef;

use super::*;

const BANDAGE: [f64; 2] = [448.0, 104.0];

fn use_it() -> RowAction<Choice> {
    RowAction {
        label: "Use".to_owned(),
        action: Choice::Settings,
        target: ActionTarget::Itself,
    }
}

/// "Quick move", hidden, on Shift+click; it tells the game `Choice::Quit`.
fn quick_move() -> KeyBarEntry<Choice> {
    KeyBarEntry {
        bindings: vec![
            Binding::mouse(MouseButton::Left).with(Modifiers::SHIFT),
            Binding::key(Key::X).with(Modifiers::SHIFT),
        ],
        hidden: true,
        ..KeyBarEntry::new("Quick move", Choice::Quit)
    }
}

/// The player's list with the medkit at [`MEDKIT`] and the bandage at [`BANDAGE`], both with a
/// "Use" action, beside a crate, and the bar holding "Quick move".
fn bar_shell() -> UiShell<Cmd, Choice> {
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![
            list(
                1,
                vec![
                    item("Medkit", Choice::Play, vec![use_it()]),
                    item("Bandage", Choice::Settings, vec![use_it()]),
                ],
            ),
            list(2, vec![item("Stone", Choice::Quit, vec![])]),
        ],
        bar: vec![quick_move()],
        ..ItemLists::default()
    });
    shell
}

fn events(shell: &mut UiShell<Cmd, Choice>) -> Vec<MenuEvent<Choice>> {
    shell.menu_mut().take_events()
}

fn selected(item: Choice) -> MenuEvent<Choice> {
    MenuEvent::SelectionChanged {
        selected: Some(RowRef {
            item,
            list: ListId(1),
        }),
    }
}

/// "Quick move" chosen with `item` of the player's list focused and selected.
fn quick_chosen(item: Choice) -> MenuEvent<Choice> {
    let row = RowRef {
        item,
        list: ListId(1),
    };
    MenuEvent::BarChosen {
        action: Choice::Quit,
        focused: Some(row.clone()),
        selected: Some(row),
    }
}

fn shift() -> Input {
    Input::Key(Key::Shift)
}

/// A left press and release at `at` (points) on `shell`, the press at `start` plus `millis`.
fn click_at(shell: &mut UiShell<Cmd, Choice>, start: Instant, millis: u64, at: [f64; 2]) {
    let left = Input::Mouse(MouseButton::Left);
    let when = |extra| start + Duration::from_millis(millis + extra);
    cursor_at(shell, at);
    shell.route_at(left, true, false, when(0));
    shell.route_at(left, false, false, when(30));
}

#[test]
fn fast_bound_clicks_each_count_on_the_item_then_under_the_pointer() {
    let start = Instant::now();
    let mut same_spot = bar_shell();
    let mut two_items = bar_shell();

    same_spot.route(shift(), true, false);
    click_at(&mut same_spot, start, 0, MEDKIT);
    click_at(&mut same_spot, start, 100, MEDKIT);
    two_items.route(shift(), true, false);
    click_at(&mut two_items, start, 0, MEDKIT);
    click_at(&mut two_items, start, 100, BANDAGE);

    assert_eq!(
        events(&mut same_spot),
        [
            selected(Choice::Play),
            quick_chosen(Choice::Play),
            quick_chosen(Choice::Play)
        ],
        "chosen twice, and no row's default action"
    );
    assert_eq!(
        events(&mut two_items),
        [
            selected(Choice::Play),
            quick_chosen(Choice::Play),
            selected(Choice::Settings),
            quick_chosen(Choice::Settings)
        ]
    );
}

#[test]
fn a_bound_click_right_after_a_plain_one_is_no_double_click() {
    let start = Instant::now();
    let mut shell = bar_shell();

    click_at(&mut shell, start, 0, MEDKIT);
    shell.route(shift(), true, false);
    click_at(&mut shell, start, 100, MEDKIT);

    assert_eq!(
        events(&mut shell),
        [selected(Choice::Play), quick_chosen(Choice::Play)],
        "the item's default action does not run"
    );
}

#[test]
fn a_modifier_let_go_where_the_screen_cannot_see_it_is_not_held() {
    let start = Instant::now();
    let backtick = Input::Key(Key::Backtick);
    let mut held = bar_shell();
    let mut console = bar_shell();
    let mut focus = bar_shell();
    let mut pressed_again = bar_shell();

    held.route(shift(), true, false);
    click_at(&mut held, start, 0, MEDKIT);
    console.route(shift(), true, false);
    assert_eq!(console.route(backtick, true, false), Routing::Opened);
    assert_eq!(console.route(shift(), false, false), Routing::Console);
    assert_eq!(console.route(backtick, true, false), Routing::Closed);
    click_at(&mut console, start, 0, MEDKIT);
    focus.route(shift(), true, false);
    focus.on_window_event(&WindowEvent::Focused(false));
    focus.on_window_event(&WindowEvent::Focused(true));
    click_at(&mut focus, start, 0, MEDKIT);
    pressed_again.route(shift(), true, false);
    pressed_again.on_window_event(&WindowEvent::Focused(false));
    pressed_again.route(shift(), true, false);
    click_at(&mut pressed_again, start, 0, MEDKIT);

    assert_eq!(
        events(&mut held),
        [selected(Choice::Play), quick_chosen(Choice::Play)],
        "a Shift that is still down counts"
    );
    assert_eq!(
        events(&mut console),
        [selected(Choice::Play)],
        "let go while the console was open"
    );
    assert_eq!(
        events(&mut focus),
        [selected(Choice::Play)],
        "let go after switching to another window"
    );
    assert_eq!(
        events(&mut pressed_again),
        [selected(Choice::Play), quick_chosen(Choice::Play)],
        "pressed again, it counts"
    );
}

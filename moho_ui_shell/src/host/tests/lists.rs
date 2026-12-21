use super::*;

const BANDAGE: [f64; 2] = [448.0, 104.0];
const STONE: [f64; 2] = [832.0, 72.0];

fn use_it() -> RowAction<Choice> {
    RowAction {
        label: "Use".to_owned(),
        action: Choice::Settings,
        target: ActionTarget::Itself,
    }
}

/// Two lists in the 1280 by 720 window: the player's, whose rows are the medkit at
/// [`MEDKIT`] and the bandage at [`BANDAGE`], both with a "Use" action, and a crate with the
/// stone at [`STONE`].
fn lists_shell() -> UiShell<Cmd, Choice> {
    let list = |id, rows| ItemList {
        id: ListId(id),
        title: String::new(),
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
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
    });
    shell
}

fn events(shell: &mut UiShell<Cmd, Choice>) -> Vec<MenuEvent<Choice>> {
    shell.menu_mut().take_events()
}

/// The texts of the held row: those that start with the hold marker.
fn held_marks(shell: &mut UiShell<Cmd, Choice>) -> Vec<String> {
    shell
        .menu_mut()
        .texts([1280.0, 720.0])
        .into_iter()
        .filter(|text| text.text.starts_with("» "))
        .map(|text| text.text)
        .collect()
}

#[test]
fn two_presses_within_300_ms_on_one_item_are_a_double_click() {
    let left = Input::Mouse(MouseButton::Left);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut quick = lists_shell();
    let mut slow = lists_shell();
    let mut other_item = lists_shell();

    cursor_at(&mut quick, MEDKIT);
    quick.route_at(left, true, false, start);
    quick.route_at(left, false, false, later(60));
    quick.route_at(left, true, false, later(250));
    cursor_at(&mut slow, MEDKIT);
    slow.route_at(left, true, false, start);
    slow.route_at(left, false, false, later(60));
    slow.route_at(left, true, false, later(400));
    cursor_at(&mut other_item, MEDKIT);
    other_item.route_at(left, true, false, start);
    other_item.route_at(left, false, false, later(60));
    cursor_at(&mut other_item, BANDAGE);
    other_item.route_at(left, true, false, later(250));

    assert_eq!(
        (events(&mut quick), held_marks(&mut quick)),
        (
            vec![MenuEvent::ActionPicked {
                action: Choice::Settings,
                item: Choice::Play,
                list: ListId(1),
                target: None,
            }],
            vec![]
        ),
        "the second press within 300 ms picks the first action and drops the hold"
    );
    assert_eq!(
        (events(&mut slow), held_marks(&mut slow)),
        (vec![], vec![]),
        "400 ms apart is two clicks: the second lets go"
    );
    assert_eq!(
        (events(&mut other_item), held_marks(&mut other_item)),
        (vec![], vec![]),
        "a press on another item is a click, not a double click"
    );
}

#[test]
fn a_left_release_reaches_the_lists_screen_with_the_cursor() {
    let left = Input::Mouse(MouseButton::Left);
    let mut shell = lists_shell();

    cursor_at(&mut shell, MEDKIT);
    let press = shell.route(left, true, false);
    cursor_at(&mut shell, STONE);
    let release = shell.route(left, false, false);

    assert_eq!((press, release), (Routing::Menu, Routing::Menu));
    assert_eq!(
        events(&mut shell),
        [MenuEvent::MoveRequested {
            item: Choice::Play,
            from: ListId(1),
            to: ListId(2),
            at: None,
        }]
    );
}

fn two_lists(first: Vec<ListRow<Choice>>, second: Vec<ListRow<Choice>>) -> ItemLists<Choice> {
    let list = |id, rows| ItemList {
        id: ListId(id),
        title: String::new(),
        layout: ListLayout::Rows,
        rows,
    };
    ItemLists {
        lists: vec![list(1, first), list(2, second)],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
    }
}

#[test]
fn a_double_click_does_not_span_a_move_that_changed_the_row_under_the_cursor() {
    let left = Input::Mouse(MouseButton::Left);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut shell = lists_shell();

    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, start);
    cursor_at(&mut shell, STONE);
    shell.route_at(left, false, false, later(50));
    let moved = events(&mut shell);
    shell.menu_mut().set_lists(two_lists(
        vec![item("Bandage", Choice::Settings, vec![use_it()])],
        vec![item("Stone", Choice::Quit, vec![])],
    ));
    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, later(150));

    assert_eq!(
        moved,
        [MenuEvent::MoveRequested {
            item: Choice::Play,
            from: ListId(1),
            to: ListId(2),
            at: None,
        }]
    );
    assert_eq!(
        (events(&mut shell), held_marks(&mut shell)),
        (vec![], vec!["» Bandage".to_owned()]),
        "the press picks up the new item; it is not a double click"
    );
}

#[test]
fn a_press_after_the_first_ones_hold_ended_is_not_a_double_click() {
    let left = Input::Mouse(MouseButton::Left);
    let right = Input::Mouse(MouseButton::Right);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut by_right_click = lists_shell();
    let mut by_release_outside = lists_shell();

    cursor_at(&mut by_right_click, MEDKIT);
    by_right_click.route_at(left, true, false, start);
    by_right_click.route_at(left, false, false, later(30));
    by_right_click.route_at(right, true, false, later(60));
    by_right_click.route_at(left, true, false, later(150));
    cursor_at(&mut by_release_outside, MEDKIT);
    by_release_outside.route_at(left, true, false, start);
    cursor_at(&mut by_release_outside, [5.0, 5.0]);
    by_release_outside.route_at(left, false, false, later(60));
    cursor_at(&mut by_release_outside, MEDKIT);
    by_release_outside.route_at(left, true, false, later(150));

    for (how, shell) in [
        ("a right click", &mut by_right_click),
        ("a release outside", &mut by_release_outside),
    ] {
        assert_eq!(
            (events(shell), held_marks(shell)),
            (vec![], vec!["» Medkit".to_owned()]),
            "after {how} the press picks the medkit up again"
        );
    }
}

#[test]
fn a_press_that_placed_a_held_item_does_not_start_a_double_click() {
    let left = Input::Mouse(MouseButton::Left);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut shell = lists_shell();
    shell.menu_mut().set_lists(two_lists(
        vec![item("Medkit", Choice::Play, vec![use_it()])],
        vec![item("Stone", Choice::Quit, vec![use_it()])],
    ));

    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, start);
    shell.route_at(left, false, false, later(50));
    cursor_at(&mut shell, STONE);
    shell.route_at(left, true, false, later(1000));
    shell.route_at(left, false, false, later(1050));
    shell.route_at(left, true, false, later(1200));

    assert_eq!(
        events(&mut shell),
        [MenuEvent::MoveRequested {
            item: Choice::Play,
            from: ListId(1),
            to: ListId(2),
            at: None,
        }],
        "the first press placed the medkit; no action was picked on the stone"
    );
    assert_eq!(held_marks(&mut shell), ["» Stone"]);
}

#[test]
fn a_right_click_on_a_list_row_opens_its_actions() {
    use crate::lists::{ActionTarget, ItemList, ItemLists, ListId, ListRow, RowAction};
    let right = Input::Mouse(MouseButton::Right);
    let size = [1280.0, 720.0];
    let lists_shell = || {
        let mut shell = shell();
        shell.menu_mut().push_lists(ItemLists {
            lists: vec![ItemList {
                id: ListId(1),
                title: "Rig".to_owned(),
                layout: crate::lists::ListLayout::Rows,
                rows: vec![ListRow {
                    label: "Magazine".to_owned(),
                    count: None,
                    tooltip: None,
                    compared: None,
                    item: Choice::Play,
                    actions: vec![RowAction {
                        label: "Unload".to_owned(),
                        action: Choice::Quit,
                        target: ActionTarget::Itself,
                    }],
                    cell: None,
                    slot: None,
                    corners: crate::lists::Corners::default(),
                }],
            }],
            back: None,
            bar: Vec::new(),
            input: crate::lists::InputPassing::TakeAll,
        });
        shell
    };
    let shows_unload = |shell: &mut UiShell<Cmd, Choice>| {
        shell
            .menu_mut()
            .texts(size)
            .iter()
            .any(|text| text.text == "Unload")
    };
    // One list is 320 wide, centred on x 640; its first row is 32 tall from y 56.
    let mut on_the_row = lists_shell();
    let mut off_the_row = lists_shell();
    cursor_at(&mut on_the_row, [640.0, 72.0]);
    cursor_at(&mut off_the_row, [5.0, 5.0]);

    let routed = on_the_row.route(right, true, false);
    on_the_row.route(right, false, false);
    off_the_row.route(right, true, false);

    assert_eq!(routed, Routing::Menu);
    assert!(shows_unload(&mut on_the_row));
    assert!(!shows_unload(&mut off_the_row));
    assert_eq!(on_the_row.menu_mut().take_events(), []);
}

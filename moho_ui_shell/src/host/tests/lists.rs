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
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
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

/// The event for `item` of list `list` becoming the selected row.
fn selected(item: Choice, list: u32) -> MenuEvent<Choice> {
    MenuEvent::SelectionChanged {
        selected: Some(crate::lists::RowRef {
            item,
            list: ListId(list),
        }),
    }
}

/// The event for `item` of list `list` becoming the carried row.
fn carried(item: Choice, list: u32) -> MenuEvent<Choice> {
    MenuEvent::CarryChanged {
        carried: Some(crate::lists::RowRef {
            item,
            list: ListId(list),
        }),
    }
}

/// The event for the carry ending.
fn dropped() -> MenuEvent<Choice> {
    MenuEvent::CarryChanged { carried: None }
}

#[test]
fn two_presses_within_300_ms_on_one_row_select_it_once_and_pick_its_first_action() {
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
            vec![
                selected(Choice::Play, 1),
                MenuEvent::ActionPicked {
                    action: Choice::Settings,
                    item: Choice::Play,
                    list: ListId(1),
                    target: None,
                }
            ],
            vec![]
        ),
        "the first press selects, the second within 300 ms picks the first action"
    );
    assert_eq!(
        (events(&mut slow), held_marks(&mut slow)),
        (vec![selected(Choice::Play, 1)], vec![]),
        "400 ms apart is two clicks: the second tells the game nothing"
    );
    assert_eq!(
        (events(&mut other_item), held_marks(&mut other_item)),
        (
            vec![selected(Choice::Play, 1), selected(Choice::Settings, 1)],
            vec![]
        ),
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
        [
            selected(Choice::Play, 1),
            carried(Choice::Play, 1),
            dropped(),
            MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
                onto: Some(Choice::Quit),
            }
        ]
    );
}

fn two_lists(first: Vec<ListRow<Choice>>, second: Vec<ListRow<Choice>>) -> ItemLists<Choice> {
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    ItemLists {
        lists: vec![list(1, first), list(2, second)],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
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
        [
            selected(Choice::Play, 1),
            carried(Choice::Play, 1),
            dropped(),
            MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
                onto: Some(Choice::Quit),
            }
        ]
    );
    assert_eq!(
        (events(&mut shell), held_marks(&mut shell)),
        (
            vec![
                MenuEvent::SelectionChanged { selected: None },
                selected(Choice::Settings, 1)
            ],
            vec![]
        ),
        "the medkit left, so its selection cleared; the press selects the bandage, and it is \
         not a double click"
    );
}

#[test]
fn a_press_after_a_drag_is_not_a_double_click() {
    let left = Input::Mouse(MouseButton::Left);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut shell = lists_shell();

    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, start);
    cursor_at(&mut shell, BANDAGE);
    shell.route_at(left, false, false, later(60));
    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, later(150));

    assert_eq!(
        (events(&mut shell), held_marks(&mut shell)),
        (
            vec![
                selected(Choice::Play, 1),
                carried(Choice::Play, 1),
                dropped()
            ],
            vec![]
        ),
        "the drag let go on the bandage; the next press on the medkit is a click, \
         not a double click, and the medkit is already selected"
    );
}

#[test]
fn a_press_after_a_far_release_with_no_hover_is_not_a_double_click() {
    let left = Input::Mouse(MouseButton::Left);
    let start = Instant::now();
    let later = |millis| start + Duration::from_millis(millis);
    let mut shell = lists_shell();

    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, start);
    shell.cursor = [MEDKIT[0] as f32 + 10.0, MEDKIT[1] as f32];
    shell.route_at(left, false, false, later(60));
    cursor_at(&mut shell, MEDKIT);
    shell.route_at(left, true, false, later(150));

    assert_eq!(
        (events(&mut shell), held_marks(&mut shell)),
        (vec![selected(Choice::Play, 1)], vec![]),
        "the release 10 points away began and ended a drag, so the next press is a click"
    );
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

    let enter = Input::Key(Key::Enter);

    cursor_at(&mut shell, MEDKIT);
    shell.route_at(enter, true, false, start);
    shell.route_at(enter, false, false, later(10));
    cursor_at(&mut shell, STONE);
    shell.route_at(left, true, false, later(1000));
    shell.route_at(left, false, false, later(1050));
    shell.route_at(left, true, false, later(1200));

    assert_eq!(
        events(&mut shell),
        [
            carried(Choice::Play, 1),
            dropped(),
            MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
                onto: Some(Choice::Quit),
            },
            selected(Choice::Quit, 2)
        ],
        "the first press placed the medkit; the second only selects the stone, and no action \
         was picked on it"
    );
    assert_eq!(held_marks(&mut shell), Vec::<String>::new());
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
                header: "Rig".into(),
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
                    overlay: None,
                }],
            }],
            back: None,
            bar: Vec::new(),
            input: crate::lists::InputPassing::TakeAll,
            frame: None,
            prompts: Vec::new(),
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

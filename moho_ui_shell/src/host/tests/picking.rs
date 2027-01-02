//! The pointer the shell asks its window for while an action waits for a second item.

use super::*;
use crate::lists::RowRef;

type Shell = UiShell<Cmd, Choice>;

/// The action every row of the medkit offers, and the item it is on.
const LOAD: Choice = Choice::Settings;
const ON_MEDKIT: Choice = Choice::Play;

/// The medkit and the bandage in list 1, and the stone in list 2, at the shell's 1280 by 720
/// window. "Load" is on the medkit only, with the given `target`.
fn picking_shell(target: ActionTarget<Choice>) -> Shell {
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    let load = RowAction {
        label: "Load".to_owned(),
        action: LOAD,
        target,
    };
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![
            list(
                1,
                vec![
                    item("Medkit", ON_MEDKIT, vec![load]),
                    item("Bandage", Choice::Settings, vec![]),
                ],
            ),
            list(2, vec![item("Stone", Choice::Quit, vec![])]),
        ],
        ..ItemLists::default()
    });
    shell
}

/// Both kinds of target that make the screen wait for a second item; the second names the stone.
fn waiting_targets() -> [(&'static str, ActionTarget<Choice>); 2] {
    [
        ("another row", ActionTarget::AnotherRow),
        (
            "a fitting row",
            ActionTarget::FittingRow(vec![RowRef {
                item: Choice::Quit,
                list: ListId(2),
            }]),
        ),
    ]
}

fn press(shell: &mut Shell, key: Key) {
    shell.route(Input::Key(key), true, false);
}

/// Starts "Load" from the medkit's action list, as a player does.
fn start_from_the_action_list(shell: &mut Shell) {
    shell.menu_mut().open_focused_actions();
    press(shell, Key::Enter);
}

/// Starts "Load" the way the game does when a key bar entry is chosen.
fn start_from_the_key_bar(shell: &mut Shell) {
    let on = RowRef {
        item: ON_MEDKIT,
        list: ListId(1),
    };
    assert!(shell.menu_mut().start_action(&on, &LOAD), "Load starts");
}

type Start = fn(&mut Shell);

const STARTS: [(&str, Start); 2] = [
    ("the action list", start_from_the_action_list),
    ("the key bar", start_from_the_key_bar),
];

#[test]
fn the_pointer_is_a_cross_only_while_a_pick_waits_on_top() {
    let ends: [(&str, Start); 3] = [
        ("choosing the stone", |shell| {
            press(shell, Key::ArrowRight);
            press(shell, Key::Enter);
        }),
        ("Escape", |shell| press(shell, Key::Escape)),
        ("closing the screen", |shell| shell.menu_mut().pop()),
    ];
    let usual = Some(CursorIcon::Default);
    let cross = Some(CursorIcon::Crosshair);

    for (kind, target) in waiting_targets() {
        for (place, start) in STARTS {
            for (how, end) in ends {
                let case = format!("{kind}, from {place}, ended by {how}");
                let mut shell = picking_shell(target.clone());
                let before = shell.pointer_change();

                start(&mut shell);
                let waiting = shell.pointer_change();
                let again = shell.pointer_change();
                end(&mut shell);
                let ended = shell.pointer_change();
                let after = shell.pointer_change();

                assert_eq!(before, None, "{case}: no change before the pick");
                assert_eq!(waiting, cross, "{case}: a cross while the pick waits");
                assert_eq!(again, None, "{case}: the window is told on a change only");
                assert_eq!(ended, usual, "{case}: the usual pointer when it ends");
                assert_eq!(after, None, "{case}");
            }

            let case = format!("{kind}, from {place}, under another screen");
            let mut shell = picking_shell(target.clone());
            start(&mut shell);
            let waiting = shell.pointer_change();

            shell.menu_mut().push(main_screen());
            let covered = shell.pointer_change();
            shell.menu_mut().pop();
            let uncovered = shell.pointer_change();

            assert_eq!(waiting, cross, "{case}");
            assert_eq!(covered, usual, "{case}: the pick does not wait on top");
            assert_eq!(uncovered, cross, "{case}: it waits on top again");
        }
    }

    let mut shell = picking_shell(ActionTarget::Itself);
    start_from_the_key_bar(&mut shell);
    assert_eq!(
        shell.pointer_change(),
        None,
        "an action that needs no second item waits for nothing"
    );
}

#[test]
fn an_item_held_to_move_keeps_the_usual_pointer() {
    let mut shell = picking_shell(ActionTarget::AnotherRow);
    start_from_the_key_bar(&mut shell);
    let waiting = shell.pointer_change();
    press(&mut shell, Key::Escape);
    let ended = shell.pointer_change();

    press(&mut shell, Key::Enter);
    let held = shell.pointer_change();

    assert_eq!(waiting, Some(CursorIcon::Crosshair));
    assert_eq!(ended, Some(CursorIcon::Default));
    assert!(shell.menu_mut().lists_holding(), "the medkit is held");
    assert_eq!(held, None, "holding an item to move is not a pick");
}

#[test]
fn the_open_console_has_the_usual_pointer() {
    for (kind, target) in waiting_targets() {
        let mut shell = picking_shell(target);
        start_from_the_key_bar(&mut shell);
        let waiting = shell.pointer_change();

        press(&mut shell, Key::Backtick);
        let console_open = shell.pointer_change();
        press(&mut shell, Key::Backtick);
        let console_closed = shell.pointer_change();

        assert_eq!(waiting, Some(CursorIcon::Crosshair), "{kind}");
        assert_eq!(
            console_open,
            Some(CursorIcon::Default),
            "{kind}: the console is above the waiting screen"
        );
        assert_eq!(
            console_closed,
            Some(CursorIcon::Crosshair),
            "{kind}: the pick waits on top again"
        );
    }
}

#[test]
fn new_lists_that_end_the_pick_give_the_usual_pointer_and_ones_that_keep_it_keep_the_cross() {
    let fitting = waiting_targets()[1].1.clone();
    let lists_with = |target| {
        picking_shell(target)
            .menu_mut()
            .top_lists()
            .cloned()
            .expect("a lists screen")
    };
    let mut without_action = lists_with(fitting.clone());
    without_action.lists[0].rows[0].actions.clear();
    let cases = [
        (
            "the action is gone",
            without_action,
            Some(CursorIcon::Default),
        ),
        (
            "the action needs another row only",
            lists_with(ActionTarget::AnotherRow),
            None,
        ),
    ];

    for (case, lists, expected) in cases {
        let mut shell = picking_shell(fitting.clone());
        start_from_the_key_bar(&mut shell);
        shell.pointer_change();

        shell.menu_mut().set_lists(lists);

        assert_eq!(shell.pointer_change(), expected, "{case}");
    }
}

//! A key held for a bar entry, as the window's input reaches it: a key the console or another
//! window took is neither a tap nor a hold.

use crate::key_bar::KeyBarEntry;

use super::*;

const HOLD: Duration = Duration::from_millis(300);

fn f() -> Input {
    Input::Key(Key::F)
}

/// "Equip" on F, which tells the game `Choice::Play`, and the hidden "Item menu" on Hold F, which
/// tells it `Choice::Settings`, on a screen with the medkit and a crate.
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
            list(1, vec![item("Medkit", Choice::Play, vec![])]),
            list(2, vec![item("Stone", Choice::Quit, vec![])]),
        ],
        bar: vec![
            KeyBarEntry {
                bindings: vec![Binding::key(Key::F)],
                ..KeyBarEntry::new("Equip", Choice::Play)
            },
            KeyBarEntry {
                bindings: vec![Binding::key(Key::F).held()],
                hidden: true,
                ..KeyBarEntry::new("Item menu", Choice::Settings)
            },
        ],
        ..ItemLists::default()
    });
    shell
}

/// The entries chosen since the last call, in order.
fn chosen_entries(shell: &mut UiShell<Cmd, Choice>) -> Vec<Choice> {
    shell
        .menu_mut()
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            MenuEvent::BarChosen { action, .. } => Some(action),
            _ => None,
        })
        .collect()
}

fn open_console(shell: &mut UiShell<Cmd, Choice>) {
    let backtick = Input::Key(Key::Backtick);
    assert_eq!(shell.route(backtick, true, false), Routing::Opened);
}

fn close_console(shell: &mut UiShell<Cmd, Choice>) {
    let backtick = Input::Key(Key::Backtick);
    assert_eq!(shell.route(backtick, true, false), Routing::Closed);
}

fn lose_focus(shell: &mut UiShell<Cmd, Choice>) {
    shell.on_window_event(&WindowEvent::Focused(false));
    shell.on_window_event(&WindowEvent::Focused(true));
}

#[test]
fn a_key_the_console_or_another_window_took_is_neither_a_tap_nor_a_hold() {
    let mut tapped = bar_shell();
    let mut held = bar_shell();
    tapped.route(f(), true, false);
    tapped.route(f(), false, false);
    held.route(f(), true, false);
    held.menu_mut().advance(HOLD);
    let tap = chosen_entries(&mut tapped);
    let hold = chosen_entries(&mut held);

    let mut console_then_clock = bar_shell();
    let mut console_then_release = bar_shell();
    let mut focus_then_clock = bar_shell();
    let mut focus_then_release = bar_shell();
    console_then_clock.route(f(), true, false);
    open_console(&mut console_then_clock);
    console_then_clock.route(f(), false, false);
    close_console(&mut console_then_clock);
    console_then_clock.menu_mut().advance(HOLD);
    console_then_release.route(f(), true, false);
    open_console(&mut console_then_release);
    close_console(&mut console_then_release);
    console_then_release.route(f(), false, false);
    console_then_release.menu_mut().advance(HOLD);
    focus_then_clock.route(f(), true, false);
    lose_focus(&mut focus_then_clock);
    focus_then_clock.menu_mut().advance(HOLD);
    focus_then_release.route(f(), true, false);
    lose_focus(&mut focus_then_release);
    focus_then_release.route(f(), false, false);
    focus_then_release.menu_mut().advance(HOLD);

    assert_eq!(tap, [Choice::Play], "a tap in the same shell");
    assert_eq!(hold, [Choice::Settings], "a hold in the same shell");
    assert_eq!(chosen_entries(&mut console_then_clock), []);
    assert_eq!(chosen_entries(&mut console_then_release), []);
    assert_eq!(chosen_entries(&mut focus_then_clock), []);
    assert_eq!(chosen_entries(&mut focus_then_release), []);
}

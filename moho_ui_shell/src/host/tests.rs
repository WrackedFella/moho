use std::collections::BTreeMap;
use std::time::Duration;

use moho_input::bindings::Binding;
use moho_input::bindings::{ActionMode, Modifiers, Trigger};
use moho_input::key::Key;
use winit::dpi::PhysicalPosition;
use winit::event::{DeviceId, MouseScrollDelta, TouchPhase};

use super::*;
use crate::console::tests::Cmd;
use crate::lists::{ActionTarget, ItemList, ItemLists, ListId, ListLayout, ListRow, RowAction};
use crate::menu::Chevron;
use crate::menu::{MenuEvent, MenuItem, MenuScreen, Slot};
use crate::settings::{EngineSetting, EngineSettings};

mod backdrop;
mod bound_click;
mod console;
mod lists;
mod menu;
mod picking;
mod scale;
mod shapes;
mod tap_hold;
mod text;
mod toasts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Play,
    Settings,
    Quit,
}

fn shell() -> UiShell<Cmd, Choice> {
    let (console, _) = Console::new(&BTreeMap::new());
    UiShell::new(console)
}

fn main_screen() -> MenuScreen<Choice> {
    let button = |label: &str, action| MenuItem::Button {
        label: label.to_owned(),
        action,
        greyed: false,
    };
    MenuScreen {
        title: None,
        items: vec![
            button("Play", Choice::Play),
            button("Settings", Choice::Settings),
            button("Quit", Choice::Quit),
        ],
        back: None,
        settings: None,
        bar: Vec::new(),
    }
}

fn menu_shell() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
    shell.menu_mut().push(main_screen());
    shell
}

/// The windowless shell's window is 1280 by 720 points; the main screen's rows centre on x
/// 640 and on these y values.
const ROW_Y: [f64; 3] = [304.0, 360.0, 416.0];

fn cursor_at(shell: &mut UiShell<Cmd, Choice>, at: [f64; 2]) {
    let routing = shell.on_window_event(&WindowEvent::CursorMoved {
        device_id: DeviceId::dummy(),
        position: PhysicalPosition::new(at[0], at[1]),
    });
    assert_eq!(routing, Routing::Game, "a cursor move is not an input");
}

fn chosen(shell: &mut UiShell<Cmd, Choice>) -> Vec<Choice> {
    shell
        .menu_mut()
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            MenuEvent::Chosen(choice) => Some(choice),
            MenuEvent::SettingsApplied(_)
            | MenuEvent::GameSettingsApplied(_)
            | MenuEvent::Captured { .. }
            | MenuEvent::DetailsToggled { .. }
            | MenuEvent::Picked { .. }
            | MenuEvent::ModeChosen { .. }
            | MenuEvent::BarChosen { .. }
            | MenuEvent::PromptChosen { .. }
            | MenuEvent::TabChosen { .. }
            | MenuEvent::SelectionChanged { .. }
            | MenuEvent::PressedEmpty { .. }
            | MenuEvent::CarryChanged { .. }
            | MenuEvent::Cleared { .. } => None,
            MenuEvent::MoveRequested { .. } => None,
            MenuEvent::ActionPicked { .. } => None,
        })
        .collect()
}

const MEDKIT: [f64; 2] = [448.0, 72.0];

fn item(label: &str, item: Choice, actions: Vec<RowAction<Choice>>) -> ListRow<Choice> {
    ListRow {
        label: label.to_owned(),
        count: None,
        tooltip: None,
        compared: None,
        item,
        actions,
        cell: None,
        slot: None,
        corners: crate::lists::Corners::default(),
        overlay: None,
    }
}

fn ammo() -> ScreenText {
    ScreenText {
        text: "30 / 30".to_owned(),
        anchor: crate::text::Anchor::BottomRight,
        offset: [-10.0, -10.0],
        size: 24.0,
        color: [255, 255, 255, 255],
        clip: None,
    }
}

/// Every vertex colour of the frame in draw order.
fn vertex_colours(frame: &UiFrame) -> Vec<[u8; 4]> {
    frame
        .meshes
        .iter()
        .flat_map(|m| m.vertices.iter().map(|v| v.color))
        .collect()
}

/// Thirty control rows, `Action 00` to `Action 29`, with the actions cycling Play, Settings,
/// Quit so a captured event names the row it came from.
fn controls_shell() -> UiShell<Cmd, Choice> {
    let actions = [Choice::Play, Choice::Settings, Choice::Quit];
    let items = (0..30)
        .map(|index| MenuItem::Control {
            label: format!("Action {index:02}"),
            action: actions[index % 3],
            slots: [Some(Binding::key(Key::R)), None],
            note: None,
            chevron: None,
            mode: None,
            changed: false,
        })
        .collect();
    let mut shell = shell();
    shell.menu_mut().push(MenuScreen {
        title: None,
        items,
        back: None,
        settings: None,
        bar: Vec::new(),
    });
    shell
}

fn captured_after_enter_and(shell: &mut UiShell<Cmd, Choice>, key: Key) -> Vec<MenuEvent<Choice>> {
    shell.route(Input::Key(Key::Enter), true, false);
    shell.route(Input::Key(key), true, false);
    shell.menu_mut().take_events()
}

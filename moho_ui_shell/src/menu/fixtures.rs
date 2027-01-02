//! Test fixtures shared by more than one file of the `menu` tests.

use moho_input::bindings::{Binding, Input, Modifiers, Trigger};
use moho_input::key::Key;

use crate::paint_role::PaintRole;
use crate::settings::EngineSettings;

use super::{ListId, MenuEvent, MenuItem, MenuScreen, MenuStack, Rect, Slot};

pub(super) const SIZE: [f32; 2] = [1280.0, 720.0];
pub(super) const COLOR: [u8; 4] = PaintRole::Text.default_color();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Play,
    Settings,
    Quit,
    Back,
}

pub(super) fn button(label: &str, action: Act) -> MenuItem<Act> {
    MenuItem::Button {
        label: label.to_owned(),
        action,
        greyed: false,
    }
}

pub(super) fn main_screen() -> MenuScreen<Act> {
    MenuScreen {
        title: None,
        items: vec![
            button("Play", Act::Play),
            button("Settings", Act::Settings),
            button("Quit", Act::Quit),
        ],
        back: None,
        settings: None,
        bar: Vec::new(),
    }
}

pub(super) fn settings_screen() -> MenuScreen<Act> {
    MenuScreen {
        title: Some("Settings".to_owned()),
        items: vec![button("Back", Act::Back)],
        back: Some(Act::Back),
        settings: None,
        bar: Vec::new(),
    }
}

pub(super) fn stack_of(screen: MenuScreen<Act>) -> MenuStack<Act> {
    let mut stack = MenuStack::new();
    stack.push(screen);
    stack
}

impl<A: Clone> MenuStack<A> {
    /// Opens the focused row's action list without a key: nothing
    /// happens while a row is held or a list is already open.
    pub(crate) fn open_focused_actions(&mut self) {
        self.through_lists(|open| {
            if !open.is_holding() && !open.actions_open() {
                open.open_actions();
            }
            ((), Vec::new())
        });
    }
}

pub(super) fn press(stack: &mut MenuStack<Act>, key: Key) {
    stack.on_key(Input::Key(key), true, false);
}

pub(super) fn chosen(stack: &mut MenuStack<Act>) -> Vec<Act> {
    stack
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            MenuEvent::Chosen(action) => Some(action),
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

pub(super) const FOCUS: [u8; 4] = [255, 220, 80, 255];

pub(super) fn rect_centre(rect: &Rect) -> [f32; 2] {
    [
        (rect.min[0] + rect.max[0]) / 2.0,
        (rect.min[1] + rect.max[1]) / 2.0,
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Bind {
    Row(usize),
    Reset,
    Apply,
    Back,
}

pub(super) const R: Option<Binding> = Some(Binding::key(Key::R));
pub(super) const NOTE: &str = "Q is used by Lean left";

pub(super) fn control(index: usize, slots: [Option<Binding>; 2]) -> MenuItem<Bind> {
    MenuItem::Control {
        label: format!("Action {index:02}"),
        action: Bind::Row(index),
        slots,
        note: None,
        chevron: None,
        mode: None,
        changed: false,
    }
}

pub(super) fn noted(index: usize, note: &str) -> MenuItem<Bind> {
    MenuItem::Control {
        label: format!("Action {index:02}"),
        action: Bind::Row(index),
        slots: [R, None],
        note: Some(note.to_owned()),
        chevron: None,
        mode: None,
        changed: false,
    }
}

pub(super) fn controls_of(count: usize) -> Vec<MenuItem<Bind>> {
    (0..count).map(|index| control(index, [R, None])).collect()
}

pub(super) fn bind_button(label: &str, action: Bind) -> MenuItem<Bind> {
    MenuItem::Button {
        label: label.to_owned(),
        action,
        greyed: false,
    }
}

pub(super) fn controls_screen(items: Vec<MenuItem<Bind>>) -> MenuScreen<Bind> {
    MenuScreen {
        title: None,
        items,
        back: Some(Bind::Back),
        settings: None,
        bar: Vec::new(),
    }
}

pub(super) fn controls_stack(items: Vec<MenuItem<Bind>>) -> MenuStack<Bind> {
    let mut stack = MenuStack::new();
    stack.push(controls_screen(items));
    stack
}

pub(super) fn key_c(stack: &mut MenuStack<Bind>, key: Key) {
    stack.on_key(Input::Key(key), true, false);
}

pub(super) fn captured(action: Bind, slot: Slot, input: Input) -> MenuEvent<Bind> {
    MenuEvent::Captured {
        action,
        slot,
        input,
    }
}

pub(super) fn shows(stack: &MenuStack<Bind>, size: [f32; 2], needle: &str) -> bool {
    stack.texts(size).iter().any(|t| t.text.contains(needle))
}

pub(super) fn row_shown(stack: &MenuStack<Bind>, index: usize) -> bool {
    shows(stack, SIZE, &format!("Action {index:02}"))
}

pub(super) fn scrolled_base() -> EngineSettings {
    EngineSettings {
        mouse_sensitivity: 2.5,
        mouse_smoothing: false,
        invert_mouse_y: false,
        master_volume: 10.0,
        sound_effect_volume: 5.0,
        music_volume: 6.0,
        ui_volume: 7.0,
        shadow_quality: 3,
        ssao_quality: 3,
        effects_quality: 3,
        scatter_quality: 3,
        window_mode: moho_core::prefs::WindowMode::Windowed,
        resolution: (1920, 1080),
    }
}

pub(super) fn details(
    index: usize,
    slot: Slot,
    trigger: Trigger,
    modifiers: Modifiers,
) -> MenuItem<Bind> {
    MenuItem::Details {
        action: Bind::Row(index),
        slot,
        trigger,
        modifiers,
    }
}

/// Enter on the focused column; a capture it starts is answered with Q. Returns the events.
pub(super) fn act(stack: &mut MenuStack<Bind>) -> Vec<MenuEvent<Bind>> {
    key_c(stack, Key::Enter);
    if stack.is_capturing() {
        key_c(stack, Key::Q);
    }
    stack.take_events()
}

pub(super) fn lists_of_acts(rows: [usize; 2]) -> crate::lists::ItemLists<Act> {
    use crate::lists::{ItemList, ItemLists, ListRow};
    let list = |id: u32, title: &str, count: usize, item: Act| ItemList {
        id: ListId(id),
        header: title.into(),
        layout: crate::lists::ListLayout::Rows,
        rows: (0..count)
            .map(|i| ListRow {
                label: format!("{title} {i}"),
                count: Some(1),
                tooltip: None,
                compared: None,
                item,
                actions: vec![],
                cell: None,
                slot: None,
                corners: crate::lists::Corners::default(),
                overlay: None,
            })
            .collect(),
    };
    ItemLists {
        lists: vec![
            list(10, "Carried", rows[0], Act::Play),
            list(20, "Container", rows[1], Act::Quit),
        ],
        back: Some(Act::Back),
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    }
}

pub(super) const RECOLOURED: [u8; 4] = [10, 200, 30, 255];
pub(super) const COLOR_OF_ENTRY: [u8; 4] = [220, 220, 220, 255];

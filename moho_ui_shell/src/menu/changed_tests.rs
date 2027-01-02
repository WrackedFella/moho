//! Which rows are marked as changed and when Apply is greyed.

use std::collections::BTreeMap;

use moho_core::prefs::WindowMode;
use moho_input::key::Key;

use crate::menu::fixtures::{
    Act, Bind, R, button, controls_screen, press, rect_centre, scrolled_base, stack_of,
};
use crate::menu::{MenuEvent, MenuItem, MenuScreen, MenuStack, layout};
use crate::paint_role::PaintRole;
use crate::settings::{EngineSetting, EngineSettings, GameChoice, GameSlider};

/// Tall enough that none of these screens scrolls.
const SIZE: [f32; 2] = [1280.0, 1000.0];

const MUSIC: usize = 0;
const SHADOW: usize = 1;
const HEAD_BOB: usize = 2;
const AMMO: usize = 3;
const APPLY: usize = 4;
const BACK: usize = 5;

fn lit() -> [u8; 4] {
    PaintRole::Text.default_color()
}

fn greyed() -> [u8; 4] {
    PaintRole::TextGreyed.default_color()
}

fn head_bob() -> GameSlider {
    GameSlider {
        key: "head_bob".to_owned(),
        label: "Head bob".to_owned(),
        min: 0,
        max: 100,
        step: 5,
        unit: "%".to_owned(),
        value: 50,
    }
}

fn ammo_readout() -> GameChoice {
    GameChoice {
        key: "ammo_readout".to_owned(),
        label: "Ammo readout".to_owned(),
        options: ["Pips", "Words", "Counter"]
            .map(str::to_owned)
            .into_iter()
            .collect(),
        value: 0,
    }
}

/// Two engine rows, two game rows, Apply, then Back, on a screen whose settings are `settings`.
fn page_with(settings: EngineSettings) -> MenuScreen<Act> {
    MenuScreen {
        title: Some("Settings".to_owned()),
        items: vec![
            MenuItem::Setting(EngineSetting::MusicVolume),
            MenuItem::Setting(EngineSetting::ShadowQuality),
            MenuItem::GameSlider(head_bob()),
            MenuItem::GameChoice(ammo_readout()),
            MenuItem::Apply,
            button("Back", Act::Back),
        ],
        back: Some(Act::Back),
        settings: Some(settings),
        bar: Vec::new(),
    }
}

fn page() -> MenuStack<Act> {
    stack_of(page_with(scrolled_base()))
}

fn focus<A: Clone>(stack: &mut MenuStack<A>, row: usize) {
    let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
    stack.hover(rect_centre(&rect), SIZE);
}

fn click<A: Clone>(stack: &mut MenuStack<A>, row: usize) {
    let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
    stack.click(rect_centre(&rect), SIZE, false);
}

/// Steps the value of `row` one step up.
fn raise(stack: &mut MenuStack<Act>, row: usize) {
    focus(stack, row);
    press(stack, Key::ArrowRight);
}

fn lower(stack: &mut MenuStack<Act>, row: usize) {
    focus(stack, row);
    press(stack, Key::ArrowLeft);
}

/// The rows that carry a mark, in row order. Each mark must sit in the panel's 16-point margin
/// left of its row, at the row's height.
fn marked_rows<A>(stack: &MenuStack<A>) -> Vec<usize> {
    let rects = layout(stack.top().expect("a screen is open"), SIZE);
    let mut rows: Vec<usize> = stack
        .marks(SIZE)
        .into_iter()
        .map(|mark| {
            let height = (mark.min[1] + mark.max[1]) / 2.0;
            let row = rects
                .iter()
                .position(|rect| (rect_centre(rect)[1] - height).abs() < 0.5)
                .unwrap_or_else(|| panic!("a mark at height {height} is on no row"));
            let rect = rects[row];
            assert!(
                mark.max[0] <= rect.min[0] && mark.min[0] >= rect.min[0] - 16.0,
                "the mark {mark:?} is in the margin left of its row {rect:?}"
            );
            row
        })
        .collect();
    rows.sort_unstable();
    rows
}

/// The colour `label` is drawn in.
fn colour_of<A>(stack: &MenuStack<A>, label: &str) -> [u8; 4] {
    stack
        .texts(SIZE)
        .into_iter()
        .find(|text| text.text == label)
        .unwrap_or_else(|| panic!("{label:?} is not drawn"))
        .color
}

/// Focuses `row`, presses Enter on it and returns the events.
fn enter_on<A: Clone>(stack: &mut MenuStack<A>, row: usize) -> Vec<MenuEvent<A>> {
    focus(stack, row);
    stack.on_key(moho_input::bindings::Input::Key(Key::Enter), true, false);
    stack.take_events()
}

#[test]
fn a_changed_row_alone_is_marked_and_apply_lights() {
    for (row, name) in [
        (MUSIC, "an engine slider"),
        (SHADOW, "an engine choice"),
        (HEAD_BOB, "a game's own slider"),
        (AMMO, "a game's own choice"),
    ] {
        let mut stack = page();
        let before = marked_rows(&stack);
        focus(&mut stack, BACK);
        let apply_before = colour_of(&stack, "Apply");

        raise(&mut stack, row);
        let after = marked_rows(&stack);
        focus(&mut stack, BACK);
        let apply_after = colour_of(&stack, "Apply");

        assert_eq!(before, Vec::<usize>::new(), "{name}: nothing is marked");
        assert_eq!(apply_before, greyed(), "{name}: Apply starts greyed");
        assert_eq!(after, [row], "{name}: that row alone is marked");
        assert_eq!(apply_after, lit(), "{name}: Apply is lit");
    }
}

#[test]
fn a_row_set_back_to_its_applied_value_loses_its_mark() {
    let mut stack = page();

    lower(&mut stack, SHADOW);
    lower(&mut stack, SHADOW);
    let away = marked_rows(&stack);
    raise(&mut stack, SHADOW);
    raise(&mut stack, SHADOW);
    let back = marked_rows(&stack);
    focus(&mut stack, BACK);

    assert_eq!(away, [SHADOW], "High to Low marks the row");
    assert_eq!(back, Vec::<usize>::new(), "back at High the mark is gone");
    assert_eq!(colour_of(&stack, "Apply"), greyed());
}

#[test]
fn a_slider_stepped_away_and_back_loses_its_mark() {
    let mut stack = stack_of(MenuScreen {
        items: vec![
            MenuItem::Setting(EngineSetting::MouseSensitivity),
            MenuItem::Apply,
        ],
        settings: Some(scrolled_base()),
        ..MenuScreen::default()
    });

    for _ in 0..3 {
        raise(&mut stack, 0);
    }
    let away = marked_rows(&stack);
    for _ in 0..3 {
        lower(&mut stack, 0);
    }
    let back = marked_rows(&stack);

    assert_eq!(away, [0]);
    assert_eq!(back, Vec::<usize>::new(), "no float digit keeps the mark");
}

#[test]
fn a_game_row_set_back_to_its_applied_value_loses_its_mark() {
    let mut stack = page();

    raise(&mut stack, HEAD_BOB);
    raise(&mut stack, AMMO);
    let away = marked_rows(&stack);
    lower(&mut stack, HEAD_BOB);
    let one_back = marked_rows(&stack);
    lower(&mut stack, AMMO);
    let both_back = marked_rows(&stack);

    assert_eq!(away, [HEAD_BOB, AMMO]);
    assert_eq!(one_back, [AMMO]);
    assert_eq!(both_back, Vec::<usize>::new());
}

#[test]
fn apply_sends_the_values_clears_every_mark_and_greys_itself() {
    let mut stack = page();
    raise(&mut stack, MUSIC);
    raise(&mut stack, HEAD_BOB);
    let marked = marked_rows(&stack);

    let events = enter_on(&mut stack, APPLY);
    focus(&mut stack, BACK);

    assert_eq!(marked, [MUSIC, HEAD_BOB]);
    assert_eq!(
        events,
        [
            MenuEvent::SettingsApplied(EngineSettings {
                music_volume: 6.5,
                ..scrolled_base()
            }),
            MenuEvent::GameSettingsApplied(BTreeMap::from([
                ("ammo_readout".to_owned(), 0),
                ("head_bob".to_owned(), 55),
            ])),
        ],
        "a lit Apply sends every value, not only the changed rows"
    );
    assert_eq!(marked_rows(&stack), Vec::<usize>::new());
    assert_eq!(colour_of(&stack, "Apply"), greyed());
}

#[test]
fn a_greyed_apply_sends_nothing() {
    let mut by_click = page();
    let mut by_enter = page();

    click(&mut by_click, APPLY);
    let clicked = by_click.take_events();
    let entered = enter_on(&mut by_enter, APPLY);

    assert_eq!(clicked, []);
    assert_eq!(entered, []);
}

#[test]
fn a_greyed_apply_after_an_apply_sends_nothing_more() {
    let mut stack = page();
    raise(&mut stack, MUSIC);

    let first = enter_on(&mut stack, APPLY);
    let second = enter_on(&mut stack, APPLY);

    assert_eq!(
        first.len(),
        2,
        "the first Apply sends both kinds: {first:?}"
    );
    assert_eq!(second, []);
}

#[test]
fn a_greyed_row_takes_the_focus_and_keeps_its_place_in_the_wrap_order() {
    let mut stack = page();

    focus(&mut stack, APPLY);
    let focused = colour_of(&stack, "Apply");
    press(&mut stack, Key::ArrowDown);
    let below = colour_of(&stack, "Back");
    press(&mut stack, Key::ArrowUp);
    let back_on_apply = colour_of(&stack, "Apply");
    focus(&mut stack, BACK);
    let unfocused = colour_of(&stack, "Apply");
    focus(&mut stack, MUSIC);
    press(&mut stack, Key::ArrowUp);
    press(&mut stack, Key::ArrowUp);
    let wrapped_past_back = colour_of(&stack, "Apply");

    assert_eq!(focused, PaintRole::TextGreyedFocused.default_color());
    assert_eq!(below, PaintRole::TextFocused.default_color());
    assert_eq!(back_on_apply, PaintRole::TextGreyedFocused.default_color());
    assert_eq!(unfocused, greyed());
    assert_eq!(
        wrapped_past_back,
        PaintRole::TextGreyedFocused.default_color(),
        "Up from the first row wraps through Back onto the greyed Apply"
    );
    assert_ne!(
        PaintRole::TextGreyedFocused.default_color(),
        PaintRole::TextFocused.default_color()
    );
    assert_ne!(
        PaintRole::TextGreyedFocused.default_color(),
        PaintRole::TextGreyed.default_color(),
        "the focus does not vanish on a greyed row"
    );
}

fn control_row(index: usize, changed: bool) -> MenuItem<Bind> {
    MenuItem::Control {
        label: format!("Action {index:02}"),
        action: Bind::Row(index),
        slots: [R, None],
        note: None,
        chevron: None,
        mode: None,
        changed,
    }
}

fn apply_button(greyed: bool) -> MenuItem<Bind> {
    MenuItem::Button {
        label: "Apply".to_owned(),
        action: Bind::Apply,
        greyed,
    }
}

fn controls(changed: bool, greyed: bool) -> Vec<MenuItem<Bind>> {
    vec![
        control_row(0, changed),
        control_row(1, false),
        apply_button(greyed),
    ]
}

#[test]
fn a_game_held_row_is_marked_and_its_button_greyed_as_the_game_says() {
    let mut stack = MenuStack::new();
    stack.push(controls_screen(controls(true, true)));

    let marked = marked_rows(&stack);
    focus(&mut stack, 1);
    let grey = colour_of(&stack, "Apply");
    let entered = enter_on(&mut stack, 2);
    let clicked = {
        click(&mut stack, 2);
        stack.take_events()
    };
    stack.set_items(controls(false, false));
    let cleared = marked_rows(&stack);
    focus(&mut stack, 1);
    let lit_now = colour_of(&stack, "Apply");
    let chosen = enter_on(&mut stack, 2);

    assert_eq!(marked, [0], "the game marked the first row alone");
    assert_eq!(grey, greyed());
    assert_eq!(
        entered,
        [],
        "Enter on the game's greyed button does nothing"
    );
    assert_eq!(clicked, [], "a click on it does nothing");
    assert_eq!(cleared, Vec::<usize>::new());
    assert_eq!(lit_now, lit());
    assert_eq!(chosen, [MenuEvent::Chosen(Bind::Apply)]);
}

#[test]
fn a_saved_fullscreen_set_back_to_fullscreen_is_unchanged() {
    let saved = EngineSettings {
        window_mode: WindowMode::Fullscreen,
        ..scrolled_base()
    };
    let mut stack = stack_of(MenuScreen {
        items: vec![
            MenuItem::Setting(EngineSetting::WindowMode),
            MenuItem::Apply,
            button("Back", Act::Back),
        ],
        settings: Some(saved),
        ..MenuScreen::default()
    });

    let untouched = marked_rows(&stack);
    enter_on(&mut stack, 0);
    let away = marked_rows(&stack);
    enter_on(&mut stack, 0);
    let back = marked_rows(&stack);
    focus(&mut stack, 2);

    assert_eq!(untouched, Vec::<usize>::new());
    assert_eq!(away, [0], "Windowed is not what was saved");
    assert_eq!(
        back,
        Vec::<usize>::new(),
        "Borderless shows what Fullscreen shows"
    );
    assert_eq!(colour_of(&stack, "Apply"), greyed());
}

#[test]
fn a_changed_control_row_does_not_light_the_engines_apply() {
    let mut stack = MenuStack::new();
    stack.push(MenuScreen {
        settings: Some(scrolled_base()),
        ..controls_screen(vec![
            MenuItem::Setting(EngineSetting::MusicVolume),
            control_row(0, true),
            MenuItem::Apply,
            crate::menu::fixtures::bind_button("Back", Bind::Back),
        ])
    });

    let marked = marked_rows(&stack);
    focus(&mut stack, 3);
    let apply = colour_of(&stack, "Apply");
    let events = enter_on(&mut stack, 2);

    assert_eq!(marked, [1], "the Control row is marked");
    assert_eq!(apply, greyed(), "the engine's Apply has nothing to send");
    assert_eq!(events, []);
}

#[test]
fn a_reader_is_told_that_a_greyed_row_is_unavailable() {
    let mut stack = page();
    let enabled = |stack: &MenuStack<Act>, label: &str| {
        stack
            .row_nodes(SIZE)
            .into_iter()
            .find(|node| node.label == label)
            .unwrap_or_else(|| panic!("{label:?} is not exposed"))
            .enabled
    };
    let mut held = MenuStack::new();
    held.push(controls_screen(controls(false, true)));

    let apply_unchanged = enabled(&stack, "Apply");
    let back = enabled(&stack, "Back");
    raise(&mut stack, MUSIC);
    let apply_changed = enabled(&stack, "Apply");
    let game_button = held
        .row_nodes(SIZE)
        .into_iter()
        .find(|node| node.label == "Apply")
        .expect("the game's button is exposed")
        .enabled;

    assert!(!apply_unchanged, "a greyed Apply is unavailable");
    assert!(back);
    assert!(apply_changed, "a lit Apply is available");
    assert!(!game_button, "so is a button the game greys");
}

#[test]
fn game_rows_sharing_a_key_are_both_marked() {
    let twin = GameSlider {
        label: "Head bob again".to_owned(),
        ..head_bob()
    };
    let mut stack = stack_of(MenuScreen {
        items: vec![
            MenuItem::GameSlider(head_bob()),
            MenuItem::GameSlider(twin),
            MenuItem::Apply,
        ],
        ..MenuScreen::default()
    });

    raise(&mut stack, 0);

    assert_eq!(marked_rows(&stack), [0, 1], "both show the one value");
}

#[test]
fn a_page_reopened_after_pop_shows_no_marks() {
    let mut stack = stack_of(crate::menu::fixtures::main_screen());
    stack.push(page_with(scrolled_base()));
    raise(&mut stack, MUSIC);
    let before = marked_rows(&stack);

    stack.pop();
    stack.push(page_with(scrolled_base()));
    let after = marked_rows(&stack);

    assert_eq!(before, [MUSIC]);
    assert_eq!(after, Vec::<usize>::new());
}

#[test]
fn set_items_keeps_the_mark_of_a_staged_game_row() {
    let mut stack = page();
    raise(&mut stack, HEAD_BOB);

    stack.set_items(page_with(scrolled_base()).items);

    assert_eq!(marked_rows(&stack), [HEAD_BOB]);
}

#[test]
fn a_game_slider_changed_alone_lights_apply_and_stepping_back_greys_it() {
    let mut stack = page();

    raise(&mut stack, HEAD_BOB);
    let away = marked_rows(&stack);
    focus(&mut stack, BACK);
    let lit_away = colour_of(&stack, "Apply");
    lower(&mut stack, HEAD_BOB);
    let back = marked_rows(&stack);
    focus(&mut stack, BACK);

    assert_eq!(away, [HEAD_BOB]);
    assert_eq!(lit_away, lit());
    assert_eq!(back, Vec::<usize>::new());
    assert_eq!(colour_of(&stack, "Apply"), greyed());
}

#[test]
fn a_game_choice_changed_alone_lights_apply_and_stepping_back_greys_it() {
    let mut stack = page();

    raise(&mut stack, AMMO);
    let away = marked_rows(&stack);
    focus(&mut stack, BACK);
    let lit_away = colour_of(&stack, "Apply");
    lower(&mut stack, AMMO);
    let back = marked_rows(&stack);
    focus(&mut stack, BACK);

    assert_eq!(away, [AMMO]);
    assert_eq!(lit_away, lit());
    assert_eq!(back, Vec::<usize>::new());
    assert_eq!(colour_of(&stack, "Apply"), greyed());
}

#[test]
fn a_greyed_button_with_the_focus_chooses_nothing_keeps_escape_and_wraps() {
    use crate::menu::fixtures::{bind_button, key_c};
    let screen = || {
        let mut items = controls(false, true);
        items.push(bind_button("Back", Bind::Back));
        controls_screen(items)
    };
    let mut by_enter = MenuStack::new();
    by_enter.push(screen());
    let mut by_click = MenuStack::new();
    by_click.push(screen());
    let mut by_escape = MenuStack::new();
    by_escape.push(screen());

    let entered = enter_on(&mut by_enter, 2);
    click(&mut by_click, 2);
    let clicked = by_click.take_events();
    focus(&mut by_escape, 2);
    key_c(&mut by_escape, Key::Escape);
    let escaped = by_escape.take_events();
    key_c(&mut by_enter, Key::ArrowDown);
    let below = colour_of(&by_enter, "Back");
    key_c(&mut by_enter, Key::ArrowUp);
    let again = colour_of(&by_enter, "Apply");

    assert_eq!(entered, []);
    assert_eq!(clicked, []);
    assert_eq!(escaped, [MenuEvent::Chosen(Bind::Back)]);
    assert_eq!(below, PaintRole::TextFocused.default_color());
    assert_eq!(again, PaintRole::TextGreyedFocused.default_color());
}

#[test]
fn marks_are_only_for_rows_in_view() {
    const SMALL: [f32; 2] = [1280.0, 720.0];
    let sliders = (0..20)
        .map(|at| {
            MenuItem::GameSlider(GameSlider {
                key: format!("k{at}"),
                label: format!("Slider {at}"),
                ..head_bob()
            })
        })
        .collect();
    let mut stack = stack_of(MenuScreen {
        items: sliders,
        ..MenuScreen::default()
    });
    press(&mut stack, Key::ArrowRight);
    let in_view = stack.marks(SMALL);

    press(&mut stack, Key::ArrowUp);
    let scrolled_away = stack.marks(SMALL);
    press(&mut stack, Key::ArrowRight);
    let last = stack.marks(SMALL);

    assert_eq!(in_view.len(), 1, "the changed first row is in view");
    assert_eq!(scrolled_away, [], "the first row is scrolled out of view");
    let bottom = *stack.visible_rows(SMALL).last().expect("rows are in view");
    assert_eq!(last.len(), 1, "one dot, for the changed row in view");
    assert_eq!(
        (last[0].min[1] + last[0].max[1]) / 2.0,
        rect_centre(&bottom)[1]
    );
}

#[test]
fn an_engine_choice_on_a_screen_without_settings_changes_nothing() {
    let mut stack = stack_of(MenuScreen {
        items: vec![
            MenuItem::Setting(EngineSetting::ShadowQuality),
            MenuItem::Apply,
        ],
        settings: None,
        ..MenuScreen::default()
    });

    press(&mut stack, Key::ArrowRight);
    press(&mut stack, Key::Enter);
    let marked = marked_rows(&stack);
    let events = enter_on(&mut stack, 1);
    focus(&mut stack, 0);

    assert_eq!(marked, Vec::<usize>::new());
    assert_eq!(colour_of(&stack, "Apply"), greyed());
    assert_eq!(events, []);
}

#[test]
fn a_click_on_a_greyed_apply_beside_a_changed_control_row_sends_nothing() {
    let mut stack = MenuStack::new();
    stack.push(MenuScreen {
        settings: Some(scrolled_base()),
        ..controls_screen(vec![
            MenuItem::Setting(EngineSetting::MusicVolume),
            control_row(0, true),
            MenuItem::Apply,
        ])
    });

    click(&mut stack, 2);
    let events = stack.take_events();

    assert_eq!(events, []);
    assert_eq!(marked_rows(&stack), [1], "the Control row keeps its mark");
}

#[test]
fn after_apply_only_a_different_changed_row_is_marked() {
    let mut stack = page();
    raise(&mut stack, HEAD_BOB);
    enter_on(&mut stack, APPLY);
    let mut items = page_with(scrolled_base()).items;
    items[HEAD_BOB] = MenuItem::GameSlider(GameSlider {
        value: 55,
        ..head_bob()
    });
    stack.set_items(items);
    let after_apply = marked_rows(&stack);

    raise(&mut stack, AMMO);

    assert_eq!(after_apply, Vec::<usize>::new());
    assert_eq!(marked_rows(&stack), [AMMO]);
}

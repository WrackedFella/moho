use super::*;

#[test]
fn hovering_a_row_focuses_it_and_a_click_chooses_it() {
    let mut shell = menu_shell();
    let left = Input::Mouse(MouseButton::Left);

    cursor_at(&mut shell, [640.0, ROW_Y[2]]);
    let enter = shell.route(Input::Key(Key::Enter), true, false);
    let focused = chosen(&mut shell);
    let press = shell.route(left, true, false);
    let release = shell.route(left, false, false);
    let clicked = chosen(&mut shell);
    cursor_at(&mut shell, [640.0, ROW_Y[1]]);
    shell.route(left, true, false);
    let clicked_settings = chosen(&mut shell);
    cursor_at(&mut shell, [5.0, 5.0]);
    shell.route(left, true, false);
    let missed = chosen(&mut shell);

    assert_eq!(
        (enter, press, release),
        (Routing::Menu, Routing::Menu, Routing::Menu)
    );
    assert_eq!(focused, [Choice::Quit], "hover moved the focus");
    assert_eq!(clicked, [Choice::Quit], "only the press chooses");
    assert_eq!(clicked_settings, [Choice::Settings]);
    assert_eq!(missed, []);
}

#[test]
fn an_open_menu_takes_every_key_and_button_including_releases() {
    let mut shell = menu_shell();
    let inputs = [
        Input::Key(Key::W),
        Input::Key(Key::Space),
        Input::Key(Key::Tab),
        Input::Key(Key::ArrowDown),
        Input::Mouse(MouseButton::Left),
        Input::Mouse(MouseButton::Right),
    ];

    for input in inputs {
        for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
            let routing = shell.route(input, pressed, repeat);

            assert_eq!(
                routing,
                Routing::Menu,
                "{input:?} pressed {pressed} repeat {repeat}"
            );
        }
    }
}

#[test]
fn captures_input_is_true_while_a_menu_is_open() {
    let mut shell = shell();
    assert!(!shell.captures_input());

    shell.menu_mut().push(main_screen());
    let open = shell.captures_input();
    shell.menu_mut().clear();

    assert!(open);
    assert!(!shell.captures_input());
}

#[test]
fn a_cursor_in_physical_pixels_hits_rows_laid_out_in_points() {
    let mut shell = menu_shell();

    shell.cursor_moved([1280.0, 832.0], 2.0);
    shell.route(Input::Key(Key::Enter), true, false);
    let scaled = chosen(&mut shell);
    shell.cursor_moved([1280.0, 720.0], 2.0);
    shell.route(Input::Key(Key::Enter), true, false);
    let other_row = chosen(&mut shell);
    cursor_at(&mut shell, [640.0, ROW_Y[0]]);
    shell.route(Input::Key(Key::Enter), true, false);
    let unscaled = chosen(&mut shell);

    assert_eq!(scaled, [Choice::Quit]);
    assert_eq!(other_row, [Choice::Settings]);
    assert_eq!(unscaled, [Choice::Play], "a windowless shell has scale 1");
}

#[test]
fn an_open_menu_draws_a_frame_and_an_empty_stack_draws_none() {
    let mut shell = shell();
    let empty = shell.ui_frame([1280, 720]);

    shell.menu_mut().push(main_screen());
    let open = shell.ui_frame([1280, 720]);
    shell.menu_mut().clear();
    let closed = shell.ui_frame([1280, 720]);

    assert_eq!(empty, None);
    let open = open.expect("an open menu draws a frame");
    assert!(!open.meshes.is_empty());
    assert!(open.meshes.iter().all(|m| !m.vertices.is_empty()));
    assert_eq!(closed, None);
}

#[test]
fn moving_the_focus_changes_the_frame_that_is_drawn() {
    let mut shell = menu_shell();
    let first = shell.ui_frame([1280, 720]).expect("an open menu draws");

    shell.route(Input::Key(Key::ArrowDown), true, false);
    let second = shell.ui_frame([1280, 720]).expect("an open menu draws");

    assert_ne!(first.meshes, second.meshes, "the highlight did not move");
}

fn drag_settings() -> EngineSettings {
    EngineSettings {
        mouse_sensitivity: 2.5,
        mouse_smoothing: false,
        invert_mouse_y: false,
        master_volume: 10.0,
        sound_effect_volume: 8.0,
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

fn drag_screen() -> MenuScreen<Choice> {
    let mut items: Vec<MenuItem<Choice>> = EngineSetting::ALL
        .into_iter()
        .map(MenuItem::Setting)
        .collect();
    items.push(MenuItem::Apply);
    MenuScreen {
        title: None,
        items,
        back: None,
        settings: Some(drag_settings()),
        bar: Vec::new(),
    }
}

/// Presses the left button with the cursor at `press_x` on the sound-effect slider, moves
/// the cursor along `held_xs` with the button down, releases it, moves along `free_xs`, then
/// applies and returns the sound-effect volume. The slider's track is taken as its row's
/// whole band, 520 to 760 points across.
fn volume_after(press_x: f64, held_xs: &[f64], free_xs: &[f64]) -> f32 {
    let screen = drag_screen();
    let rows = crate::menu::layout(&screen, [1280.0, 720.0]);
    let centre_y =
        |setting_row: usize| f64::from((rows[setting_row].min[1] + rows[setting_row].max[1]) / 2.0);
    let sound_effect_row = EngineSetting::ALL
        .iter()
        .position(|row| *row == EngineSetting::SoundEffectVolume)
        .expect("the sound-effect row is listed");
    let slider_y = centre_y(sound_effect_row);
    let left = Input::Mouse(MouseButton::Left);
    let mut shell = shell();
    shell.menu_mut().push(screen);
    // Applying sends nothing while nothing is changed, and a drag can end on the applied value, so
    // the first row, which has the focus, is stepped.
    shell.route(Input::Key(Key::ArrowRight), true, false);

    cursor_at(&mut shell, [press_x, slider_y]);
    shell.route(left, true, false);
    for &x in held_xs {
        cursor_at(&mut shell, [x, slider_y]);
    }
    shell.route(left, false, false);
    for &x in free_xs {
        cursor_at(&mut shell, [x, slider_y]);
    }
    for _ in sound_effect_row..EngineSetting::ALL.len() {
        shell.route(Input::Key(Key::ArrowDown), true, false);
    }
    shell.route(Input::Key(Key::Enter), true, false);

    let events = shell.menu_mut().take_events();
    match events.as_slice() {
        [MenuEvent::SettingsApplied(applied)] => applied.sound_effect_volume,
        other => panic!("expected one SettingsApplied, got {other:?}"),
    }
}

#[test]
fn dragging_a_slider_follows_the_cursor_snapped_to_its_step() {
    let pressed = volume_after(592.0, &[], &[]);
    let dragged_right = volume_after(592.0, &[712.0], &[]);
    let dragged_back = volume_after(592.0, &[712.0, 652.0], &[]);
    let snapped = volume_after(592.0, &[669.52], &[]);
    let past_left = volume_after(592.0, &[10.0, 0.0], &[]);
    let past_right = volume_after(592.0, &[1279.0], &[]);
    let after_release = volume_after(592.0, &[], &[712.0, 760.0]);

    assert_eq!(pressed, 3.0, "the press itself sets the value");
    assert_eq!(dragged_right, 8.0);
    assert_eq!(dragged_back, 5.5);
    assert_eq!(snapped, 6.0, "6.23 snaps to the nearest 0.5");
    assert_eq!(past_left, 0.0);
    assert_eq!(past_right, 10.0);
    assert_eq!(after_release, 3.0, "a released button no longer drags");
}

fn drawn(shell: &mut UiShell<Cmd, Choice>, needle: &str) -> bool {
    shell
        .menu_mut()
        .texts([1280.0, 720.0])
        .iter()
        .any(|t| t.text.contains(needle))
}

fn wheel(shell: &mut UiShell<Cmd, Choice>, delta: MouseScrollDelta) -> Routing {
    shell.on_window_event(&WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta,
        phase: TouchPhase::Moved,
    })
}

#[test]
fn the_wheel_scrolls_a_menu_by_rows_without_moving_focus() {
    let mut by_lines = controls_shell();
    let mut by_pixels = controls_shell();
    let mut at_cursor = controls_shell();
    let mut closed = shell();
    let down = |lines: f32| MouseScrollDelta::LineDelta(0.0, -lines);
    let pixels = |y: f64| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -y));

    by_lines.route(Input::Key(Key::ArrowDown), true, false);
    let line_routing = wheel(&mut by_lines, down(1.0));
    let after_line = (
        drawn(&mut by_lines, "Action 00"),
        drawn(&mut by_lines, "Action 02"),
        drawn(&mut by_lines, "Action 03"),
        drawn(&mut by_lines, "Action 21"),
    );
    let kept_focus = captured_after_enter_and(&mut by_lines, Key::Q);
    wheel(&mut by_lines, down(100.0));
    let at_end = (
        drawn(&mut by_lines, "Action 29"),
        drawn(&mut by_lines, "Action 10"),
    );
    wheel(&mut by_lines, down(-100.0));
    let back_at_top = drawn(&mut by_lines, "Action 00");
    wheel(&mut by_pixels, pixels(16.0));
    let half_row = drawn(&mut by_pixels, "Action 00");
    wheel(&mut by_pixels, pixels(16.0));
    let whole_row = (
        drawn(&mut by_pixels, "Action 00"),
        drawn(&mut by_pixels, "Action 01"),
    );
    cursor_at(&mut at_cursor, [640.0, 72.0]);
    wheel(&mut at_cursor, pixels(32.0));
    let rehovered = captured_after_enter_and(&mut at_cursor, Key::Q);
    let closed_routing = wheel(&mut closed, down(1.0));

    assert_eq!(line_routing, Routing::Menu);
    assert_eq!(
        after_line,
        (false, false, true, true),
        "one notch is three rows"
    );
    assert_eq!(
        kept_focus,
        [MenuEvent::Captured {
            action: Choice::Settings,
            slot: Slot::Primary,
            input: Input::Key(Key::Q)
        }],
        "the wheel left the focus on row 1, out of view"
    );
    assert_eq!(at_end, (true, false), "the list stops at its last row");
    assert!(back_at_top);
    assert!(half_row, "half a row is remembered, not drawn");
    assert_eq!(whole_row, (false, true), "two halves make a row");
    assert_eq!(
        rehovered,
        [MenuEvent::Captured {
            action: Choice::Settings,
            slot: Slot::Primary,
            input: Input::Key(Key::Q)
        }],
        "the row now under the cursor took the focus"
    );
    assert_eq!(closed_routing, Routing::Game, "no menu, no wheel capture");
}

#[test]
fn a_scrolled_controls_page_draws_a_frame() {
    let mut shell = controls_shell();
    let top = shell.ui_frame([1280, 720]).expect("an open menu draws");

    wheel(&mut shell, MouseScrollDelta::LineDelta(0.0, -1.0));
    let scrolled = shell.ui_frame([1280, 720]).expect("an open menu draws");

    assert!(!top.meshes.is_empty());
    assert!(!scrolled.meshes.is_empty());
    assert!(scrolled.meshes.iter().all(|m| !m.vertices.is_empty()));
    assert_ne!(top.meshes, scrolled.meshes, "the rows moved");
}

#[test]
fn an_expanded_controls_page_with_a_checkbox_draws_a_frame() {
    let control = |label: &str, action, chevron, mode| MenuItem::Control {
        label: label.to_owned(),
        action,
        slots: [Some(Binding::key(Key::R)), None],
        note: None,
        chevron: Some(chevron),
        mode: Some(mode),
        changed: false,
    };
    let details = |slot, trigger, modifiers| MenuItem::Details {
        action: Choice::Play,
        slot,
        trigger,
        modifiers,
    };
    let mut shell = shell();
    shell.menu_mut().push(MenuScreen {
        title: Some("Controls".to_owned()),
        items: vec![
            control("Crouch", Choice::Play, Chevron::Open, ActionMode::Toggle),
            details(Slot::Primary, Trigger::Hold, Modifiers::CTRL),
            details(Slot::Secondary, Trigger::Press, Modifiers::NONE),
            MenuItem::Button {
                label: "Reset".to_owned(),
                action: Choice::Quit,
                greyed: false,
            },
            control(
                "Sprint",
                Choice::Settings,
                Chevron::Closed,
                ActionMode::Hold,
            ),
        ],
        back: None,
        settings: None,
        bar: Vec::new(),
    });

    let frame = shell.ui_frame([1280, 720]).expect("an open menu draws");

    let texts: Vec<String> = shell
        .menu_mut()
        .texts([1280.0, 720.0])
        .into_iter()
        .map(|t| t.text)
        .collect();
    for expected in [
        "v",
        ">",
        "[x] Toggle",
        "[ ] Toggle",
        "Kind: Hold",
        "Mod: Ctrl",
        "Kind: Press",
        "Mod: None",
        "Primary",
        "Secondary",
    ] {
        assert!(
            texts.iter().any(|t| t.contains(expected)),
            "{expected:?} is not drawn: {texts:?}"
        );
    }
    assert!(!frame.meshes.is_empty());
    assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
}

#[test]
fn a_right_click_clears_only_when_the_cursor_is_on_the_focused_slot() {
    let right = Input::Mouse(MouseButton::Right);
    let cleared = |at: [f64; 2]| {
        let mut shell = controls_shell();
        cursor_at(&mut shell, at);
        shell.route(right, true, false);
        shell.menu_mut().take_events()
    };
    // Row 0 is focused on its primary slot; rows are 32 tall from y 56, 640 wide from x 320,
    // and a row's label column is its first 240 points.
    let on_focused_slot = [320.0 + 360.0, 72.0];
    let over_other_label = [320.0 + 100.0, 104.0];
    let at_window_edge = [1279.0, 719.0];

    let on_slot = cleared(on_focused_slot);
    let on_label = cleared(over_other_label);
    let in_space = cleared(at_window_edge);

    assert_eq!(
        on_slot,
        [MenuEvent::Cleared {
            action: Choice::Play,
            slot: Slot::Primary
        }]
    );
    assert_eq!(on_label, [], "a label is not the focused slot");
    assert_eq!(in_space, [], "empty space is not the focused slot");
}

const W: Input = Input::Key(Key::W);
const R: Input = Input::Key(Key::R);

fn over_play_screen(input: crate::lists::InputPassing) -> ItemLists<Choice> {
    ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: String::new().into(),
            layout: ListLayout::Rows,
            rows: vec![item("Medkit", Choice::Play, vec![])],
        }],
        back: None,
        bar: vec![crate::key_bar::KeyBarEntry {
            label: "Loot all".to_owned(),
            bindings: vec![Binding::key(Key::R)],
            greyed: false,
            hidden: false,
            action: Choice::Quit,
        }],
        input,
        frame: None,
        prompts: Vec::new(),
    }
}

/// A lists screen over a running game, whose key bar holds R.
fn over_play_shell() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
    shell
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::PassUnused));
    shell
}

#[test]
fn a_routed_left_press_outside_every_list_queues_pressed_empty_once() {
    let left = Input::Mouse(MouseButton::Left);
    let mut shell = shell();
    shell
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::TakeAll));

    cursor_at(&mut shell, [5.0, 5.0]);
    let press = shell.route(left, true, false);
    let release = shell.route(left, false, false);
    let first = shell.menu_mut().take_events();
    shell.route(left, true, false);
    shell.route(left, false, false);
    let second = shell.menu_mut().take_events();

    assert_eq!((press, release), (Routing::Menu, Routing::Menu));
    assert_eq!(
        first,
        [MenuEvent::PressedEmpty { list: None }],
        "one event for the press, none for the release"
    );
    assert_eq!(
        second,
        [MenuEvent::PressedEmpty { list: None }],
        "each press on empty space is reported once"
    );
}

#[test]
fn w_on_a_screen_over_play_routes_to_the_game() {
    let mut shell = over_play_shell();

    let routing = shell.route(W, true, false);

    assert_eq!(routing, Routing::Game);
}

#[test]
fn r_on_a_screen_over_play_chooses_its_bar_entry_and_routes_to_the_menu() {
    let mut shell = over_play_shell();

    let routing = shell.route(R, true, false);

    assert_eq!(routing, Routing::Menu);
    assert_eq!(
        shell.menu_mut().take_events(),
        [MenuEvent::BarChosen {
            action: Choice::Quit,
            focused: Some(crate::lists::RowRef {
                item: Choice::Play,
                list: ListId(1),
            }),
            selected: None,
        }]
    );
}

#[test]
fn enter_escape_arrows_and_every_mouse_button_stay_with_a_screen_over_play() {
    let mut shell = over_play_shell();
    let inputs = [
        Input::Key(Key::Enter),
        Input::Key(Key::Escape),
        Input::Key(Key::ArrowUp),
        Input::Key(Key::ArrowDown),
        Input::Key(Key::ArrowLeft),
        Input::Key(Key::ArrowRight),
        Input::Mouse(MouseButton::Left),
        Input::Mouse(MouseButton::Right),
        Input::Mouse(MouseButton::Middle),
    ];

    for input in inputs {
        for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
            let routing = shell.route(input, pressed, repeat);

            assert_eq!(
                routing,
                Routing::Menu,
                "{input:?} pressed {pressed} repeat {repeat}"
            );
        }
    }
}

#[test]
fn the_wheel_stays_with_a_screen_over_play() {
    let mut shell = over_play_shell();

    let by_lines = wheel(&mut shell, MouseScrollDelta::LineDelta(0.0, -1.0));
    let by_pixels = wheel(
        &mut shell,
        MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -32.0)),
    );

    assert_eq!(by_lines, Routing::Menu);
    assert_eq!(by_pixels, Routing::Menu);
}

#[test]
fn a_release_follows_its_press_on_a_screen_over_play() {
    let mut shell = over_play_shell();

    let w_press = shell.route(W, true, false);
    let w_release = shell.route(W, false, false);
    let r_press = shell.route(R, true, false);
    let r_release = shell.route(R, false, false);

    assert_eq!(w_press, Routing::Game);
    assert_eq!(w_release, Routing::Game, "W's press went to the game");
    assert_eq!(r_press, Routing::Menu);
    assert_eq!(r_release, Routing::Menu, "R's press went to the screen");
}

#[test]
fn w_held_as_a_screen_over_play_opens_is_released_to_the_game() {
    let mut shell = shell();

    let press = shell.route(W, true, false);
    shell
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::PassUnused));
    let release = shell.route(W, false, false);
    let second_release = shell.route(W, false, false);

    assert_eq!(press, Routing::Game, "no screen open: play gets W");
    assert_eq!(release, Routing::Game, "the game still holds W");
    assert_eq!(
        second_release,
        Routing::Menu,
        "the first release ended the hold; a stray one is the screen's"
    );
}

#[test]
fn a_capturing_controls_screen_pushed_over_a_screen_over_play_takes_w() {
    let mut shell = over_play_shell();
    let screen = MenuScreen {
        title: None,
        items: vec![MenuItem::Control {
            label: "Fire".to_owned(),
            action: Choice::Play,
            slots: [Some(Binding::key(Key::R)), None],
            note: None,
            chevron: None,
            mode: None,
            changed: false,
        }],
        back: None,
        settings: None,
        bar: Vec::new(),
    };

    shell.menu_mut().push(screen);
    shell.route(Input::Key(Key::Enter), true, false);
    let capturing = shell.menu_mut().is_capturing();
    let routing = shell.route(W, true, false);

    assert!(capturing, "Enter starts a capture on the Controls row");
    assert_eq!(routing, Routing::Menu);
    assert_eq!(
        shell.menu_mut().take_events(),
        [MenuEvent::Captured {
            action: Choice::Play,
            slot: Slot::Primary,
            input: W,
        }]
    );
}

#[test]
fn an_unmarked_lists_screen_and_a_menu_screen_take_w_as_today() {
    let mut unmarked = shell();
    unmarked
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::TakeAll));
    let mut pause = menu_shell();

    let on_lists = unmarked.route(W, true, false);
    let lists_release = unmarked.route(W, false, false);
    let on_menu = pause.route(W, true, false);
    let menu_release = pause.route(W, false, false);

    assert_eq!(on_lists, Routing::Menu);
    assert_eq!(lists_release, Routing::Menu);
    assert_eq!(on_menu, Routing::Menu);
    assert_eq!(menu_release, Routing::Menu);
}

#[test]
fn the_open_console_takes_w_over_a_screen_over_play() {
    let mut shell = over_play_shell();

    let opening = shell.route(Input::Key(Key::Backtick), true, false);
    let press = shell.route(W, true, false);

    assert_eq!(opening, Routing::Opened);
    assert_eq!(press, Routing::Console);
}

#[test]
fn a_repeated_w_on_a_screen_over_play_routes_to_the_game() {
    let mut shell = over_play_shell();

    let first = shell.route(W, true, false);
    let repeat = shell.route(W, true, true);
    let release = shell.route(W, false, false);

    assert_eq!(first, Routing::Game);
    assert_eq!(repeat, Routing::Game);
    assert_eq!(release, Routing::Game);
}

#[test]
fn popping_a_pause_screen_back_to_a_screen_over_play_passes_w_again() {
    let mut shell = over_play_shell();

    shell.menu_mut().push(main_screen());
    let over_pause = shell.route(W, true, false);
    shell.route(W, false, false);
    shell.menu_mut().pop();
    let popped = shell.route(W, true, false);

    assert_eq!(over_pause, Routing::Menu, "the pause screen takes all");
    assert_eq!(popped, Routing::Game, "the inventory passes W again");
}

#[test]
fn w_held_as_an_unmarked_screen_opens_releases_to_the_menu_as_today() {
    let mut shell = shell();

    let press = shell.route(W, true, false);
    shell
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::TakeAll));
    let release = shell.route(W, false, false);

    assert_eq!(press, Routing::Game);
    assert_eq!(release, Routing::Menu);
}

#[test]
fn a_repeat_of_a_held_bar_key_on_a_screen_over_play_keeps_its_release_for_the_game() {
    let mut shell = shell();

    let press = shell.route(R, true, false);
    shell
        .menu_mut()
        .push_lists(over_play_screen(crate::lists::InputPassing::PassUnused));
    let repeat = shell.route(R, true, true);
    let release = shell.route(R, false, false);

    assert_eq!(press, Routing::Game, "no screen open: play gets R");
    assert_eq!(repeat, Routing::Menu, "R is a bar key on the screen");
    assert_eq!(release, Routing::Game, "the game still holds R");
}

#[test]
fn a_passed_w_queues_no_menu_event() {
    let mut shell = over_play_shell();

    let press = shell.route(W, true, false);
    let release = shell.route(W, false, false);

    assert_eq!((press, release), (Routing::Game, Routing::Game));
    assert_eq!(shell.menu_mut().take_events(), []);
}

fn tall_grid(id: u32, prefix: &str) -> ItemList<Choice> {
    ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Grid {
            width: 4,
            empty_rows: 1,
        },
        rows: (0..21u16)
            .map(|at| ListRow {
                cell: Some(crate::lists::GridCell {
                    at: crate::lists::GridPos { column: 0, row: at },
                    width: 1,
                    height: 1,
                }),
                ..item(&format!("{prefix}{at}"), Choice::Play, vec![])
            })
            .collect(),
    }
}

fn grid_labels(shell: &mut UiShell<Cmd, Choice>) -> Vec<String> {
    shell
        .menu_mut()
        .cells([1280.0, 720.0])
        .into_iter()
        .filter_map(|cell| cell.label)
        .collect()
}

#[test]
fn the_wheel_over_an_unfocused_grid_scrolls_that_grid_and_not_the_focused_one() {
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![tall_grid(1, "a"), tall_grid(2, "b")],
        back: None,
        bar: vec![],
        input: crate::lists::InputPassing::TakeAll,
        frame: Some(crate::lists::Frame::default()),
        prompts: Vec::new(),
    });
    let over_second = shell
        .menu_mut()
        .cells([1280.0, 720.0])
        .into_iter()
        .find(|cell| cell.label.as_deref() == Some("b0"))
        .map(|cell| {
            [
                f64::from((cell.rect.min[0] + cell.rect.max[0]) / 2.0),
                f64::from((cell.rect.min[1] + cell.rect.max[1]) / 2.0),
            ]
        })
        .expect("the second grid shows its first row");
    cursor_at(&mut shell, over_second);
    shell.route(Input::Key(Key::ArrowLeft), true, false);
    shell.route(Input::Key(Key::ArrowLeft), false, false);

    let routing = wheel(&mut shell, MouseScrollDelta::LineDelta(0.0, -3.0));
    let labels = grid_labels(&mut shell);

    assert_eq!(routing, Routing::Menu);
    assert!(
        labels.contains(&"a0".to_owned()),
        "the focused first grid stays at its head: {labels:?}"
    );
    assert!(
        !labels.contains(&"b0".to_owned()),
        "the grid under the cursor scrolled: {labels:?}"
    );
}

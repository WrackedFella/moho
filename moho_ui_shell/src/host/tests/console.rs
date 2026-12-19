use super::*;

#[test]
fn the_console_key_opens_the_console_over_a_menu() {
    let mut shell = menu_shell();
    let backtick = Input::Key(Key::Backtick);

    let opening = shell.route(backtick, true, false);
    let typed = shell.route(Input::Key(Key::Enter), true, false);
    let closing = shell.route(backtick, true, false);
    let after = shell.route(Input::Key(Key::Enter), true, false);

    assert_eq!(opening, Routing::Opened);
    assert_eq!(typed, Routing::Console);
    assert_eq!(closing, Routing::Closed);
    assert_eq!(after, Routing::Menu);
    assert_eq!(
        chosen(&mut shell),
        [Choice::Play],
        "the console kept its Enter"
    );
    assert!(shell.menu_mut().is_open());
}

#[test]
fn a_cursor_moving_under_an_open_console_keeps_the_menus_focus() {
    let mut shell = menu_shell();
    shell.route(Input::Key(Key::Backtick), true, false);

    cursor_at(&mut shell, [640.0, ROW_Y[2]]);
    shell.route(Input::Key(Key::Backtick), true, false);
    shell.route(Input::Key(Key::Enter), true, false);

    assert_eq!(chosen(&mut shell), [Choice::Play]);
}

#[test]
fn the_toggle_key_is_not_fed_to_egui() {
    let mut shell = shell();
    let backtick = Input::Key(Key::Backtick);

    let opening = shell.route(backtick, true, false);
    let typed = shell.route(Input::Key(Key::W), true, false);
    let closing = shell.route(backtick, true, false);

    assert_eq!(opening, Routing::Opened);
    assert_eq!(typed, Routing::Console);
    assert_eq!(closing, Routing::Closed);
}

#[test]
fn a_focus_loss_with_the_console_open_goes_to_the_game() {
    let mut shell = shell();
    shell.route(Input::Key(Key::Backtick), true, false);

    let routing = shell.on_window_event(&WindowEvent::Focused(false));

    assert_eq!(routing, Routing::Game);
    assert!(shell.captures_input());
}

#[test]
fn an_open_console_captures_input_and_a_closed_one_does_not() {
    let mut shell = shell();
    assert!(!shell.captures_input());

    shell.route(Input::Key(Key::Backtick), true, false);

    assert!(shell.captures_input());
}

#[test]
fn a_closed_console_draws_no_frame() {
    let mut shell = shell();

    assert_eq!(shell.ui_frame([800, 600]), None);
}

#[test]
fn an_open_console_frame_has_meshes_and_the_font_texture() {
    let mut shell = shell();
    shell.console_mut().open();

    let frame = shell.ui_frame([800, 600]);

    let frame = frame.expect("an open console draws a frame");
    assert!(!frame.meshes.is_empty());
    assert!(!frame.textures_set.is_empty());
    assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
}

#[test]
fn the_open_console_fills_the_bottom_300_points_of_the_screen_width() {
    let mut shell = shell();
    shell.console_mut().open();

    let frame = shell.ui_frame([800, 600]).expect("an open console draws");

    let positions: Vec<[f32; 2]> = frame
        .meshes
        .iter()
        .flat_map(|m| m.vertices.iter().map(|v| v.pos))
        .collect();
    let min_x = positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
    let max_x = positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
    let min_y = positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
    let max_y = positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert_eq!(frame.pixels_per_point, 1.0);
    assert!(min_x.abs() <= 1.0, "left edge at {min_x}");
    assert!((max_x - 800.0).abs() <= 1.0, "right edge at {max_x}");
    assert!((min_y - 300.0).abs() <= 1.0, "top edge at {min_y}");
    assert!((max_y - 600.0).abs() <= 1.0, "bottom edge at {max_y}");
}

#[test]
fn a_long_log_scrolls_inside_a_234_point_window_above_the_input_line() {
    let mut shell = shell();
    shell.console_mut().open();
    for i in 0..60 {
        shell.console_mut().submit(&format!("line {i}"));
    }

    let frame = shell.ui_frame([800, 600]).expect("an open console draws");

    let log = frame
        .meshes
        .iter()
        .max_by_key(|m| m.vertices.len())
        .expect("the log is drawn");
    let height = log.clip_rect.max[1] - log.clip_rect.min[1];
    assert!((height - 234.0).abs() <= 1.0, "log window is {height} tall");
    assert!(log.clip_rect.min[1] >= 300.0, "log starts above the panel");
    assert!(log.clip_rect.max[1] <= 600.0, "log ends below the panel");
}

#[test]
fn the_console_key_is_never_captured_and_opening_the_console_cancels_capture() {
    let mut shell = controls_shell();
    let backtick = Input::Key(Key::Backtick);

    let start = shell.route(Input::Key(Key::Enter), true, false);
    let opening = shell.route(backtick, true, false);
    let closing = shell.route(backtick, true, false);
    let after = shell.route(Input::Key(Key::Q), true, false);
    let quiet = shell.menu_mut().take_events();
    let again = captured_after_enter_and(&mut shell, Key::W);

    assert_eq!(start, Routing::Menu);
    assert_eq!(opening, Routing::Opened, "the console key is not a capture");
    assert_eq!(closing, Routing::Closed);
    assert_eq!(after, Routing::Menu);
    assert_eq!(quiet, [], "opening the console ended the capture");
    assert_eq!(
        again,
        [MenuEvent::Captured {
            action: Choice::Play,
            slot: Slot::Primary,
            input: Input::Key(Key::W)
        }],
        "a new capture still works"
    );
}

#[test]
fn the_console_shell_debug_names_the_shell_and_whether_the_console_is_open() {
    let mut shell = shell();
    let closed = format!("{shell:?}");

    shell.console_mut().open();
    let open = format!("{shell:?}");

    assert!(closed.contains("UiShell"), "{closed}");
    assert!(closed.contains("console_open: false"), "{closed}");
    assert!(open.contains("console_open: true"), "{open}");
}

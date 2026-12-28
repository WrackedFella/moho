use proptest::prelude::*;

use super::*;
use crate::lists::RowRef;

fn nonzero(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value).expect("the test sizes are above zero")
}

fn full_hd() -> [NonZeroU16; 2] {
    [nonzero(1920), nonzero(1080)]
}

/// A shell designed for 1920 by 1080 whose item screen has a medkit and a bandage.
fn designed_item_shell() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
    shell.set_design_size(nonzero(1920), nonzero(1080));
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: "Pack".to_owned().into(),
            layout: ListLayout::Rows,
            rows: vec![
                item("Medkit", Choice::Play, vec![]),
                item("Bandage", Choice::Settings, vec![]),
            ],
        }],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    });
    shell
}

/// Every vertex of the item screen drawn into a window of `window` pixels, as a share of the
/// window, and the frame's pixels per point.
fn shares_of(window: [u32; 2]) -> (Vec<[f32; 2]>, f32) {
    let mut shell = designed_item_shell();

    let frame = shell.ui_frame(window).expect("an open item screen draws");

    let shares = frame
        .meshes
        .iter()
        .flat_map(|mesh| mesh.vertices.iter())
        .map(|vertex| {
            [
                vertex.pos[0] * frame.pixels_per_point / window[0] as f32,
                vertex.pos[1] * frame.pixels_per_point / window[1] as f32,
            ]
        })
        .collect();
    (shares, frame.pixels_per_point)
}

#[test]
fn an_item_screen_paints_the_same_points_at_every_16_by_9_window() {
    let (reference, reference_scale) = shares_of([1920, 1080]);

    for window in [[1280, 720], [2560, 1440], [3840, 2160]] {
        let (shares, scale) = shares_of(window);

        assert!(
            (scale - window[0] as f32 / 1920.0).abs() < 1e-4,
            "{window:?} scales to {scale} pixels per point"
        );
        assert!((reference_scale - 1.0).abs() < 1e-4);
        assert_eq!(shares.len(), reference.len(), "{window:?} vertex count");
        for (index, (share, expected)) in shares.iter().zip(&reference).enumerate() {
            assert!(
                (share[0] - expected[0]).abs() < 0.006 && (share[1] - expected[1]).abs() < 0.006,
                "{window:?} vertex {index} sits at {share:?} of the window, not {expected:?}"
            );
        }
    }
}

proptest! {
    #[test]
    fn the_design_size_always_fits_at_one_scale(
        width in 16u32..8000,
        height in 16u32..8000,
        system in 0.5f64..4.0,
    ) {
        let scale = pixels_per_point(Some(full_hd()), [width, height], system);

        let (laid_width, laid_height) = (scale * 1920.0, scale * 1080.0);
        prop_assert!(laid_width <= f64::from(width) + 1e-6, "{laid_width} points wide in {width}");
        prop_assert!(laid_height <= f64::from(height) + 1e-6, "{laid_height} tall in {height}");
        prop_assert!(
            laid_width >= f64::from(width) - 1e-6 || laid_height >= f64::from(height) - 1e-6,
            "neither side is filled: {laid_width} by {laid_height} in {width} by {height}"
        );
    }
}

#[test]
fn an_ultrawide_window_adds_room_at_the_sides_and_a_four_by_three_one_above_and_below() {
    let ultrawide = pixels_per_point(Some(full_hd()), [3440, 1440], 1.0);
    let four_by_three = pixels_per_point(Some(full_hd()), [1024, 768], 1.0);

    assert_eq!(ultrawide, 1440.0 / 1080.0);
    assert_eq!(four_by_three, 1024.0 / 1920.0);
}

#[test]
fn the_systems_scale_does_not_change_the_points_of_a_designed_ui() {
    let at_100 = pixels_per_point(Some(full_hd()), [1920, 1080], 1.0);

    for system in [1.25, 1.5, 2.0, 3.0] {
        let scaled = pixels_per_point(Some(full_hd()), [1920, 1080], system);

        assert_eq!(scaled, at_100, "system scale {system}");
    }
    assert_eq!(at_100, 1.0);
}

#[test]
fn a_click_on_a_scaled_window_selects_the_item_under_it() {
    let mut shell = designed_item_shell();
    let medkit = shell.menu_mut().visible_rows([1920.0, 1080.0])[1];
    let middle = [
        f64::from(medkit.min[0] + medkit.max[0]) / 2.0,
        f64::from(medkit.min[1] + medkit.max[1]) / 2.0,
    ];
    let to_pixels = 1280.0 / 1920.0;

    cursor_at(&mut shell, [middle[0] * to_pixels, middle[1] * to_pixels]);
    shell.route(Input::Mouse(MouseButton::Left), true, false);

    assert_eq!(
        shell.menu_mut().take_events(),
        [MenuEvent::SelectionChanged {
            selected: Some(RowRef {
                item: Choice::Play,
                list: ListId(1),
            }),
        }]
    );
}

#[test]
fn without_a_design_size_points_follow_the_systems_scale() {
    let mut undesigned = shell();

    undesigned.cursor_moved([640.0, 360.0], 2.0);

    assert_eq!(pixels_per_point(None, [1920, 1080], 1.5), 1.5);
    assert_eq!(pixels_per_point(None, [800, 600], 2.0), 2.0);
    assert_eq!(undesigned.screen_points(), [1280.0, 720.0]);
    assert_eq!(undesigned.cursor, [320.0, 180.0]);
}

#[test]
fn a_designed_windowless_shell_has_a_screen_of_the_design_size() {
    let mut designed = shell();
    designed.set_design_size(nonzero(1920), nonzero(1080));

    assert_eq!(designed.screen_points(), [1920.0, 1080.0]);
}

#[test]
fn the_first_frame_after_a_resize_has_the_new_screen_size() {
    let mut shell = shell();
    shell.set_design_size(nonzero(1920), nonzero(1080));
    shell.console_mut().open();
    shell.ui_frame([1280, 720]).expect("an open console draws");

    let frame = shell.ui_frame([2560, 1440]).expect("an open console draws");

    let right_edge = frame
        .meshes
        .iter()
        .flat_map(|mesh| mesh.vertices.iter().map(|vertex| vertex.pos[0]))
        .fold(f32::MIN, f32::max);
    assert!((frame.pixels_per_point - 2560.0 / 1920.0).abs() < 1e-4);
    assert!(
        // A stale 1280-pixel screen would end 1280 pixels short; the console's stroke and feather
        // overhang the edge by under two pixels at this scale.
        (right_edge * frame.pixels_per_point - 2560.0).abs() <= 2.0,
        "the console ends at {right_edge} points, not the new width"
    );
}

#[test]
fn a_window_with_no_area_keeps_a_finite_scale() {
    for window in [[0, 720], [1280, 0], [0, 0]] {
        let scale = pixels_per_point(Some(full_hd()), window, 1.5);

        assert_eq!(scale, 1.5, "{window:?} keeps the system's scale");
    }
    let drawn = pixels_per_point(Some(full_hd()), [1280, 720], 1.5);
    assert!(
        (drawn - 1280.0 / 1920.0).abs() < 1e-9,
        "a window with area scales"
    );
}

#[test]
fn ctrl_plus_in_the_console_does_not_change_the_scale() {
    let mut shell = shell();
    shell.set_design_size(nonzero(1920), nonzero(1080));
    shell.console_mut().open();

    shell.ui_frame([1280, 720]).expect("an open console draws");

    assert!(
        !shell.context.options(|options| options.zoom_with_keyboard),
        "egui's own zoom keys must be off"
    );
}

#[test]
fn a_ctrl_plus_key_event_leaves_the_shells_scale_alone() {
    let mut shell = shell();
    shell.set_design_size(nonzero(1920), nonzero(1080));
    shell.console_mut().open();
    let before = shell.ui_frame([1280, 720]).expect("an open console draws");
    let ctrl_plus = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        )),
        events: vec![egui::Event::Key {
            key: egui::Key::Plus,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                ctrl: true,
                command: true,
                ..egui::Modifiers::NONE
            },
        }],
        ..egui::RawInput::default()
    };

    let mut output = shell.context.run_ui(ctrl_plus, |_| {});
    output.textures_delta.set.clear();
    output.textures_delta.free.clear();
    let mut next = shell.context.run_ui(egui::RawInput::default(), |_| {});
    next.textures_delta.set.clear();
    next.textures_delta.free.clear();

    assert!((before.pixels_per_point - 2.0 / 3.0).abs() < 1e-4);
    assert!(
        (shell.context.zoom_factor() - before.pixels_per_point).abs() < 1e-6,
        "the key changed egui's zoom to {}",
        shell.context.zoom_factor()
    );
}

#[test]
fn measuring_text_before_any_frame_warms_up_at_the_design_scale() {
    let mut shell = shell();
    shell.set_design_size(nonzero(1920), nonzero(1080));

    shell.text_width("Medkit", 16.0).expect("a valid size");

    assert!(
        (shell.context.pixels_per_point() - 2.0 / 3.0).abs() < 1e-4,
        "the warm-up pass ran at {} pixels per point",
        shell.context.pixels_per_point()
    );
}

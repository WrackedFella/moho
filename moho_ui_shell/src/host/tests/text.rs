use super::*;
use crate::text;

#[test]
fn set_text_yields_meshes_on_the_font_texture() {
    let mut shell = shell();
    shell.set_texts(vec![ammo()]).expect("valid texts");

    let frame = shell.ui_frame([800, 600]);

    let frame = frame.expect("set text draws a frame with the console closed");
    assert!(!frame.meshes.is_empty());
    assert!(!frame.textures_set.is_empty());
    assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
    assert!(
        frame
            .meshes
            .iter()
            .all(|m| frame.textures_set.iter().any(|s| s.id == m.texture))
    );
}

#[test]
fn set_text_is_cleared_by_the_frame_that_paints_it() {
    let mut shell = shell();
    shell.set_texts(vec![ammo()]).expect("valid texts");
    assert!(shell.ui_frame([800, 600]).is_some());

    let next = shell.ui_frame([800, 600]);

    assert_eq!(next, None);
}

#[test]
fn a_skipped_frame_leaves_only_the_latest_text() {
    let mut fresh = shell();
    let mut shell = shell();
    let latest = ScreenText {
        text: "29 / 30".to_owned(),
        ..ammo()
    };
    shell
        .set_texts(vec![ScreenText {
            text: "30 / 30".to_owned(),
            ..ammo()
        }])
        .expect("valid texts");
    shell.set_texts(vec![latest.clone()]).expect("valid texts");
    fresh.set_texts(vec![latest]).expect("valid texts");

    let frame = shell.ui_frame([800, 600]).expect("the latest text draws");

    let expected = fresh.ui_frame([800, 600]).expect("the fresh shell draws");
    assert!(!frame.meshes.is_empty());
    assert_eq!(frame.meshes, expected.meshes);
}

fn text_of(text: &str, anchor: crate::text::Anchor) -> ScreenText {
    ScreenText {
        text: text.to_owned(),
        anchor,
        offset: [0.0, 0.0],
        size: 24.0,
        color: [255, 255, 255, 255],
        clip: None,
    }
}

#[test]
fn every_text_set_this_frame_is_drawn() {
    use crate::text::Anchor;
    let mut shell = shell();
    shell
        .set_texts(vec![
            text_of("alpha", Anchor::TopLeft),
            text_of("bravo", Anchor::Top),
            text_of("charlie", Anchor::BottomRight),
        ])
        .expect("valid texts");

    let frame = shell.ui_frame([800, 600]);

    let frame = frame.expect("set texts draw a frame");
    assert!(!frame.meshes.is_empty());
    assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
}

#[test]
fn set_text_clears_when_the_console_is_open_too() {
    let mut shell = shell();
    shell.set_texts(vec![ammo()]).expect("valid texts");
    shell.console_mut().open();
    assert!(shell.ui_frame([800, 600]).is_some());
    shell.console_mut().close();

    let next = shell.ui_frame([800, 600]);

    assert_eq!(next, None);
}

#[test]
fn a_refused_list_replaces_the_text_with_none() {
    for size in [0.0, -5.0, f32::NAN] {
        let mut shell = shell();
        shell.set_texts(vec![ammo()]).expect("a valid list is set");

        let refused = shell.set_texts(vec![ammo(), ScreenText { size, ..ammo() }]);

        assert!(refused.is_err(), "size {size} was accepted");
        assert_eq!(shell.ui_frame([800, 600]), None, "size {size}");
    }
}

#[test]
fn empty_text_draws_no_meshes_and_does_not_panic_the_frame() {
    let mut shell = shell();
    shell
        .set_texts(vec![ScreenText {
            text: String::new(),
            ..ammo()
        }])
        .expect("valid texts");

    let frame = shell.ui_frame([800, 600]);

    let frame = frame.expect("a set text still runs the frame");
    assert!(frame.meshes.is_empty());
}

const PICKUP: &str = "Pick up Carbine, 5.45 [F]";

/// The rect `text::paint` gives `text` at `size` on a fresh context.
fn painted_rect(text: &str, size: f32) -> egui::Rect {
    let ctx = egui::Context::default();
    let texts = [ScreenText {
        text: text.to_owned(),
        size,
        ..text_of(text, crate::text::Anchor::TopLeft)
    }];
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..egui::RawInput::default()
    };

    let mut rects = Vec::new();
    let mut output = ctx.run_ui(input, |ui| rects = text::paint(ui.ctx(), &texts));
    output.textures_delta.clear();

    assert!(!output.shapes.is_empty(), "the pass painted nothing");
    rects.pop().expect("one text, one rect")
}

#[test]
fn text_width_is_the_width_the_shell_draws() {
    let mut shell = shell();
    for size in [16.0, 24.0] {
        let drawn = painted_rect(PICKUP, size);

        let width = shell.text_width(PICKUP, size).expect("a valid size");

        assert!(width > 0.0, "size {size}: measured {width}");
        assert!(
            (width - drawn.width()).abs() <= 1e-3,
            "size {size}: measured {width}, drawn {}",
            drawn.width()
        );
        let padding = 8.0;
        let panel_width = width + 2.0 * padding;
        assert!(
            drawn.width() + 2.0 * padding <= panel_width + 1e-3,
            "size {size}: the line overflows a {panel_width} point panel"
        );
    }
    let short = shell.text_width("Pick up", 16.0).expect("a valid size");
    let long = shell.text_width(PICKUP, 16.0).expect("a valid size");
    assert!(0.0 < short && short < long, "{short} vs {long}");
    assert_eq!(shell.text_width("", 16.0), Ok(0.0));
}

#[test]
fn text_width_before_any_frame_measures_and_the_atlas_still_arrives() {
    let mut shell = shell();

    let width = shell.text_width(PICKUP, 16.0).expect("a valid size");
    shell
        .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
        .expect("valid texts");
    let frame = shell.ui_frame([800, 600]).expect("the text draws a frame");

    assert!(width > 0.0, "a fresh shell measured {width}");
    assert!(!frame.meshes.is_empty(), "the text painted nothing");
    for mesh in &frame.meshes {
        let first = frame
            .textures_set
            .iter()
            .find(|set| set.id == mesh.texture)
            .unwrap_or_else(|| panic!("no texture {:?} is set", mesh.texture));
        assert_eq!(
            first.pos, None,
            "the first upload of {:?} is a partial update: the atlas was lost",
            mesh.texture
        );
    }
}

#[test]
fn text_width_refuses_a_bad_size() {
    for size in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut shell = shell();

        let refused = shell.text_width(PICKUP, size);

        assert!(
            matches!(refused, Err(TextWidthError::BadSize { size: s }) if s.to_bits() == size.to_bits()),
            "size {size}: {refused:?}"
        );
    }
}

/// How many uploads each texture got in `frame`, and how many of those were full ones.
fn uploads(frame: &UiFrame) -> BTreeMap<u64, (usize, usize)> {
    let mut counts = BTreeMap::new();
    for set in &frame.textures_set {
        let entry = counts.entry(set.id.0).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += usize::from(set.pos.is_none());
    }
    counts
}

fn measured_then_text(measurements: usize) -> UiFrame {
    let mut shell = shell();
    for _ in 0..measurements {
        shell.text_width(PICKUP, 16.0).expect("a valid size");
    }
    shell
        .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
        .expect("valid texts");
    shell.ui_frame([800, 600]).expect("the text draws a frame")
}

#[test]
fn measuring_twice_uploads_the_atlas_once_like_measuring_once() {
    let once = measured_then_text(1);
    let twice = measured_then_text(2);

    assert_eq!(uploads(&twice), uploads(&once));
    assert_eq!(twice.textures_set.len(), once.textures_set.len());
    for set in &twice.textures_set {
        let first = twice
            .textures_set
            .iter()
            .find(|other| other.id == set.id)
            .expect("the id is set");
        assert_eq!(first.pos, None, "{:?} starts with a partial update", set.id);
    }
    for (id, (_, full)) in uploads(&twice) {
        assert_eq!(full, 1, "texture {id} has {full} full uploads");
    }
}

#[test]
fn a_frame_with_nothing_queued_keeps_the_measured_atlas_for_the_next_frame() {
    let mut shell = shell();
    shell.text_width(PICKUP, 16.0).expect("a valid size");

    let idle = shell.ui_frame([800, 600]);
    shell
        .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
        .expect("valid texts");
    let drawn = shell.ui_frame([800, 600]).expect("the text draws a frame");
    shell
        .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
        .expect("valid texts");
    let again = shell.ui_frame([800, 600]).expect("the text draws a frame");

    assert_eq!(idle, None, "nothing was queued");
    assert!(!drawn.meshes.is_empty());
    for mesh in &drawn.meshes {
        let first = drawn
            .textures_set
            .iter()
            .find(|set| set.id == mesh.texture)
            .unwrap_or_else(|| panic!("no texture {:?} is set", mesh.texture));
        assert_eq!(first.pos, None, "the atlas was lost by the idle frame");
    }
    assert!(
        again.textures_set.iter().all(|set| set.pos.is_some()),
        "a full upload was delivered twice: {:?}",
        uploads(&again)
    );
}

#[test]
fn a_painted_pin_holds_its_text_and_blocks_a_press_on_the_row_beneath() {
    use crate::lists::{Pin, Popup, RowRef};
    use crate::menu::SETTING_SIZE;

    const NOTE: &str = "A long note on the medkit that the pin must hold whole";
    const STONE: [f64; 2] = [832.0, 72.0];
    let size = [1280.0, 720.0];
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    let pinned_shell = || {
        let mut shell = shell();
        shell.menu_mut().push_lists(ItemLists {
            lists: vec![
                list(1, vec![item("Medkit", Choice::Play, vec![])]),
                list(2, vec![item("Stone", Choice::Quit, vec![])]),
            ],
            back: None,
            bar: Vec::new(),
            input: crate::lists::InputPassing::TakeAll,
            frame: None,
            prompts: Vec::new(),
        });
        shell
    };
    let mut control = pinned_shell();
    let mut shell = pinned_shell();
    shell.menu_mut().pin_tooltip(Pin {
        at: RowRef {
            item: Choice::Play,
            list: ListId(1),
        },
        caption: None,
        tooltip: NOTE.into(),
    });
    let note_width = shell.text_width(NOTE, SETTING_SIZE).expect("a valid size");

    shell.ui_frame([1280, 720]).expect("an open menu draws");
    let painted = shell.menu_mut().tooltips(size, &|_, _| note_width);
    cursor_at(&mut shell, STONE);
    shell.route(Input::Mouse(MouseButton::Left), true, false);
    let blocked = shell.menu_mut().take_events();
    cursor_at(&mut control, STONE);
    control.route(Input::Mouse(MouseButton::Left), true, false);
    let unblocked = control.menu_mut().take_events();

    assert_eq!(painted.len(), 1, "{painted:?}");
    let panel = painted[0].panel;
    assert!(
        panel.max[0] - panel.min[0] >= note_width,
        "the panel holds the whole line: {panel:?} for {note_width}"
    );
    assert!(panel.min[0] >= 0.0 && panel.max[0] <= size[0]);
    assert!(
        panel.min[0] < STONE[0] as f32 && (STONE[0] as f32) < panel.max[0],
        "a note this long goes right of the first list, over Stone: {panel:?}"
    );
    assert_eq!(shell.menu_mut().popup(), Some(Popup::Pinned));
    assert_eq!(blocked, [], "the press on the pin reaches nothing beneath");
    assert_eq!(
        unblocked,
        [MenuEvent::SelectionChanged {
            selected: Some(RowRef {
                item: Choice::Quit,
                list: ListId(2)
            })
        }],
        "without the pin the press selects Stone"
    );
}

#[test]
fn text_width_of_an_empty_line_is_zero_and_bad_sizes_are_refused_before_and_after_measuring() {
    let bad_sizes = [f32::NAN, 0.0, -1.0, f32::INFINITY, f32::NEG_INFINITY];
    for measured_first in [false, true] {
        let mut shell = shell();
        if measured_first {
            shell.text_width(PICKUP, 16.0).expect("a valid size");
        }

        let empty = shell.text_width("", 16.0);
        let tiny = shell.text_width("a", f32::MIN_POSITIVE);

        assert_eq!(empty, Ok(0.0), "measured first: {measured_first}");
        assert!(tiny.is_ok(), "measured first: {measured_first}: {tiny:?}");
        for size in bad_sizes {
            let refused = shell.text_width("", size);
            assert!(
                matches!(refused, Err(TextWidthError::BadSize { size: s }) if s.to_bits() == size.to_bits()),
                "size {size}: {refused:?}"
            );
        }
    }
}

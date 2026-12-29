use egui::epaint::TextShape;

use super::*;
use crate::lists::{Frame, InputPassing, Pin, RowRef};
use crate::text::Anchor;
use crate::{PaintRole, ToastSettings};

const SCREEN: [f32; 2] = [1280.0, 720.0];
const MAGAZINE: &str = "Magazine full";
const CALIBER: &str = "Wrong caliber";

fn colour(rgba: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3])
}

fn strip_fill() -> egui::Color32 {
    colour([16, 16, 24, 190])
}

fn text_fill() -> egui::Color32 {
    colour([220, 220, 220, 255])
}

fn secs(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn millis(count: u64) -> Duration {
    Duration::from_millis(count)
}

fn flat(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat(s, out)),
        egui::Shape::Noop => {}
        other => out.push(other.clone()),
    }
}

/// What `paint` draws into a window of `size` points, in paint order.
fn painted_at(shell: &mut UiShell<Cmd, Choice>, size: [f32; 2]) -> Vec<egui::Shape> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| shell.paint(ui.ctx()));
    output.textures_delta.clear();
    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        flat(&clipped.shape, &mut shapes);
    }
    shapes
}

fn painted(shell: &mut UiShell<Cmd, Choice>) -> Vec<egui::Shape> {
    painted_at(shell, SCREEN)
}

/// The glyphs a text shape draws, so a line cut with an ellipsis reads as drawn.
fn drawn(text: &TextShape) -> String {
    text.galley
        .rows
        .iter()
        .flat_map(|row| row.glyphs.iter())
        .map(|glyph| glyph.chr)
        .collect()
}

fn texts(shapes: &[egui::Shape]) -> Vec<(usize, &TextShape)> {
    shapes
        .iter()
        .enumerate()
        .filter_map(|(at, shape)| match shape {
            egui::Shape::Text(text) => Some((at, text)),
            _ => None,
        })
        .collect()
}

fn text_of<'a>(shapes: &'a [egui::Shape], message: &str) -> Option<(usize, &'a TextShape)> {
    texts(shapes)
        .into_iter()
        .find(|(_, text)| text.galley.job.text == message)
}

fn text_rect(text: &TextShape) -> egui::Rect {
    egui::Rect::from_min_size(text.pos, text.galley.size())
}

/// The colour a text shape is drawn in, opacity applied.
fn text_colour(text: &TextShape) -> egui::Color32 {
    let colour = text.galley.job.sections[0].format.color;
    let colour = if colour == egui::Color32::PLACEHOLDER {
        text.fallback_color
    } else {
        colour
    };
    colour.gamma_multiply(text.opacity_factor)
}

fn filled(shape: &egui::Shape) -> Option<(egui::Rect, egui::Color32)> {
    match shape {
        egui::Shape::Rect(rect) => Some((rect.rect, rect.fill)),
        _ => None,
    }
}

/// The rects painted in `fill`, with their place in paint order.
fn fills(shapes: &[egui::Shape], fill: egui::Color32) -> Vec<(usize, egui::Rect)> {
    shapes
        .iter()
        .enumerate()
        .filter_map(|(at, shape)| filled(shape).map(|(rect, color)| (at, rect, color)))
        .filter(|(_, _, color)| *color == fill)
        .map(|(at, rect, _)| (at, rect))
        .collect()
}

/// The smallest filled rect that holds `inner`: a toast's strip, whatever its colour is now.
fn strip_around(shapes: &[egui::Shape], inner: egui::Rect) -> (usize, egui::Rect, egui::Color32) {
    shapes
        .iter()
        .enumerate()
        .filter_map(|(at, shape)| filled(shape).map(|(rect, color)| (at, rect, color)))
        .filter(|(_, rect, _)| rect.contains_rect(inner))
        .min_by(|a, b| a.1.area().total_cmp(&b.1.area()))
        .expect("a strip holds the toast's text")
}

/// The strip and the text of the toast reading `message`, as painted.
fn toast_of(
    shapes: &[egui::Shape],
    message: &str,
) -> (egui::Rect, egui::Color32, egui::Rect, egui::Color32) {
    let (_, text) = text_of(shapes, message).unwrap_or_else(|| panic!("{message:?} is painted"));
    let (_, strip, fill) = strip_around(shapes, text_rect(text));
    (strip, fill, text_rect(text), text_colour(text))
}

fn near(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= 0.5,
        "{what}: {actual}, expected {expected}"
    );
}

fn same_rect(actual: egui::Rect, expected: egui::Rect, what: &str) {
    for (a, e) in [
        (actual.min.x, expected.min.x),
        (actual.min.y, expected.min.y),
        (actual.max.x, expected.max.x),
        (actual.max.y, expected.max.y),
    ] {
        assert!(
            (a - e).abs() <= 0.01,
            "{what}: {actual:?}, expected {expected:?}"
        );
    }
}

/// A shell whose item screen holds a medkit and a bandage.
fn item_screen() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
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
        input: InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    });
    shell
}

#[test]
fn a_toast_draws_alone_and_over_a_screen_in_its_own_colours_at_the_same_place() {
    let mut alone = shell();
    let mut over = item_screen();
    for shell in [&mut alone, &mut over] {
        shell.toasts_mut().send(MAGAZINE);
    }
    let width = alone.text_width(MAGAZINE, 18.0).expect("a valid size");

    let on_its_own = painted(&mut alone);
    let on_a_screen = painted(&mut over);

    let mut places = Vec::new();
    for (name, shapes) in [("alone", &on_its_own), ("over a screen", &on_a_screen)] {
        let (at, text) =
            text_of(shapes, MAGAZINE).unwrap_or_else(|| panic!("{name}: the text is painted"));
        let text_box = text_rect(text);
        let strips = fills(shapes, strip_fill());
        assert_eq!(strips.len(), 1, "{name}: one strip in the strip colour");
        let (strip_at, strip) = strips[0];
        assert!(strip_at < at, "{name}: the text is over its strip");
        assert_eq!(text_colour(text), text_fill(), "{name}: the text's colour");
        assert_eq!(
            text.galley.job.sections[0].format.font_id.size, 18.0,
            "{name}: 18-point text"
        );
        assert_eq!(text.galley.rows.len(), 1, "{name}: one line");
        near(
            strip.min.x,
            text_box.min.x - 16.0,
            "16 points of padding left",
        );
        near(
            strip.max.x,
            text_box.max.x + 16.0,
            "16 points of padding right",
        );
        near(
            strip.min.y,
            text_box.min.y - 8.0,
            "8 points of padding above",
        );
        near(
            strip.max.y,
            text_box.max.y + 8.0,
            "8 points of padding below",
        );
        near(
            strip.width(),
            width + 32.0,
            "as wide as its text and padding",
        );
        near(strip.center().x, 640.0, "centred");
        near(strip.min.y, 24.0, "24 points down");
        places.push(strip);
    }
    same_rect(places[0], places[1], "the strip over a screen");
    let strip_at = fills(&on_a_screen, strip_fill())[0].0;
    let dim = on_a_screen
        .iter()
        .rposition(|shape| filled(shape).is_some_and(|(_, fill)| fill == colour([0, 0, 0, 153])))
        .expect("the screen's dim is painted");
    let panel = on_a_screen
        .iter()
        .rposition(|shape| filled(shape).is_some_and(|(_, fill)| fill == colour([16, 16, 24, 240])))
        .expect("the screen's panel is painted");
    assert!(
        dim < strip_at && panel < strip_at,
        "the toast is over the screen"
    );
    assert_eq!(
        fills(&on_a_screen, colour([0, 0, 0, 153])).len(),
        1,
        "the toast is not dimmed or dimmed again"
    );
}

#[test]
fn a_toast_follows_its_roles_when_a_game_recolours_them() {
    let mut shell = shell();
    shell.toasts_mut().send(MAGAZINE);
    shell
        .menu_mut()
        .palette_mut()
        .set(PaintRole::ToastStrip, [200, 30, 60, 255]);
    shell
        .menu_mut()
        .palette_mut()
        .set(PaintRole::ToastText, [1, 2, 3, 255]);

    let shapes = painted(&mut shell);

    let (_, fill, _, ink) = toast_of(&shapes, MAGAZINE);
    assert_eq!(fill, colour([200, 30, 60, 255]));
    assert_eq!(ink, colour([1, 2, 3, 255]));
    assert_eq!(fills(&shapes, strip_fill()), []);
}

#[test]
fn a_toast_stays_while_a_screen_opens_and_closes_and_the_paint_stops_once_it_is_gone() {
    let mut shell = shell();
    shell.toasts_mut().send(MAGAZINE);
    let alone = shell.ui_frame([1280, 720]);
    let before = toast_of(&painted(&mut shell), MAGAZINE).0;

    shell.toasts_mut().advance(secs(1));
    shell.menu_mut().push(main_screen());
    let opened = toast_of(&painted(&mut shell), MAGAZINE).0;
    shell.toasts_mut().advance(millis(500));
    shell.menu_mut().pop();
    let closed = toast_of(&painted(&mut shell), MAGAZINE).0;
    let drawing = shell.ui_frame([1280, 720]);
    shell.toasts_mut().advance(millis(1500));
    let fading = shell.toasts_mut().showing().count();
    shell.toasts_mut().advance(millis(300));
    let gone = shell.toasts_mut().showing().count();
    let after = shell.ui_frame([1280, 720]);

    assert!(alone.is_some(), "a toast alone draws a frame");
    assert!(drawing.is_some(), "a toast still draws a frame");
    same_rect(opened, before, "the toast as a screen opens");
    same_rect(closed, before, "the toast as the screen closes");
    assert_eq!(
        fading, 1,
        "2 seconds on, with the screen gone, it is fading"
    );
    assert_eq!(gone, 0, "it goes after its 2 seconds and its fade");
    assert_eq!(after, None, "nothing shows, so nothing is drawn");
}

fn unmultiplied(fill: egui::Color32) -> [u8; 4] {
    fill.to_srgba_unmultiplied()
}

fn within(actual: u8, expected: u8, tolerance: u8) -> bool {
    actual.abs_diff(expected) <= tolerance
}

#[test]
fn a_fading_toast_is_fainter_and_a_pulsing_strip_is_nearer_its_texts_colour() {
    let mut fading = shell();
    fading.toasts_mut().send(MAGAZINE);
    fading.toasts_mut().advance(secs(3));
    let full = toast_of(&painted(&mut fading), MAGAZINE);
    fading.toasts_mut().advance(millis(150));
    let half = toast_of(&painted(&mut fading), MAGAZINE);
    fading.toasts_mut().advance(millis(120));
    let nearly = toast_of(&painted(&mut fading), MAGAZINE);

    let mut pulsing = shell();
    pulsing.toasts_mut().send(MAGAZINE);
    pulsing.toasts_mut().advance(secs(1));
    let calm = toast_of(&painted(&mut pulsing), MAGAZINE);
    pulsing.toasts_mut().send(MAGAZINE);
    let start = toast_of(&painted(&mut pulsing), MAGAZINE);
    pulsing.toasts_mut().advance(millis(150));
    let middle = toast_of(&painted(&mut pulsing), MAGAZINE);
    pulsing.toasts_mut().advance(millis(150));
    let end = toast_of(&painted(&mut pulsing), MAGAZINE);
    pulsing.toasts_mut().advance(secs(1));
    let later = toast_of(&painted(&mut pulsing), MAGAZINE);

    assert_eq!((full.1, full.3), (strip_fill(), text_fill()), "no fade yet");
    let [r, g, b, a] = unmultiplied(half.1);
    assert!(
        within(a, 95, 2) && within(r, 16, 3) && within(g, 16, 3) && within(b, 24, 3),
        "halfway through the fade the strip is half as opaque: {:?}",
        unmultiplied(half.1)
    );
    let [r, g, b, a] = unmultiplied(half.3);
    assert!(
        within(a, 128, 2) && within(r, 220, 3) && within(g, 220, 3) && within(b, 220, 3),
        "halfway through the fade the text is half as opaque: {:?}",
        unmultiplied(half.3)
    );
    let [_, _, _, faint] = unmultiplied(nearly.1);
    let [_, _, _, text_faint] = unmultiplied(nearly.3);
    assert!(0 < faint && faint < 20, "almost gone: strip alpha {faint}");
    assert!(
        0 < text_faint && text_faint < 30,
        "almost gone: text alpha {text_faint}"
    );
    same_rect(half.0, full.0, "a fading strip does not move");
    same_rect(half.2, full.2, "a fading text does not move or change size");

    let share = |fill: egui::Color32| {
        let [r, ..] = unmultiplied(fill);
        (f32::from(r) - 16.0) / (220.0 - 16.0)
    };
    assert_eq!(calm.1, strip_fill());
    let [_, _, b, a] = unmultiplied(start.1);
    let started = share(start.1);
    assert!(
        (0.2..=0.4).contains(&started),
        "the pulse starts about 30% of the way to the text's colour: {started}"
    );
    assert!(
        (0.2..=0.4).contains(&((f32::from(b) - 24.0) / (220.0 - 24.0))) && a >= 190,
        "blue and alpha move the same way: {:?}",
        unmultiplied(start.1)
    );
    let midway = share(middle.1);
    assert!(
        0.0 < midway && midway < started,
        "the pulse is falling back: {started} then {midway}"
    );
    assert_eq!(end.1, strip_fill(), "300 ms on the pulse is over");
    assert_eq!(later.1, strip_fill(), "it pulses once");
    assert_eq!(start.3, text_fill(), "the pulse leaves the text's colour");
    same_rect(start.0, calm.0, "a pulsing strip is the size it was");
    same_rect(start.2, calm.2, "a pulsing text is the size it was");
}

/// The part of an item screen a toast is drawn over.
#[derive(Clone, Copy, Debug)]
enum Part {
    Tooltip,
    Pin,
    ActionList,
}

const TIP_PANEL: [u8; 4] = [7, 8, 9, 255];
const PIN_PANEL: [u8; 4] = [9, 8, 7, 255];
const ACTION_PANEL: [u8; 4] = [5, 6, 7, 255];

/// A framed item screen in which the medkit has a tooltip and an action, with a colour of its
/// own on each part that can sit under a toast.
fn framed_screen() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: "Pack".to_owned().into(),
            layout: ListLayout::Rows,
            rows: vec![
                ListRow {
                    tooltip: Some("Stops bleeding while it is worn.".into()),
                    ..item(
                        "Medkit",
                        Choice::Play,
                        vec![RowAction {
                            label: "Use".to_owned(),
                            action: Choice::Settings,
                            target: ActionTarget::Itself,
                        }],
                    )
                },
                item("Bandage", Choice::Settings, vec![]),
            ],
        }],
        back: None,
        bar: Vec::new(),
        input: InputPassing::TakeAll,
        frame: Some(Frame::default()),
        prompts: Vec::new(),
    });
    let palette = shell.menu_mut().palette_mut();
    palette.set(PaintRole::TooltipPanel, TIP_PANEL);
    palette.set(PaintRole::PinnedPanel, PIN_PANEL);
    palette.set(PaintRole::ActionPanel, ACTION_PANEL);
    shell
}

/// Some point of the medkit's row.
fn on_the_medkit(shell: &mut UiShell<Cmd, Choice>) -> [f32; 2] {
    (0..90)
        .flat_map(|row| {
            (0..160).map(move |column| [column as f32 * 8.0 + 4.0, row as f32 * 8.0 + 4.0])
        })
        .find(|point| shell.menu_mut().lists_row_at(*point, SCREEN) == Some((ListId(1), 0)))
        .expect("the medkit's row is on screen")
}

#[test]
fn a_toast_draws_over_a_tooltip_a_pin_and_an_action_list() {
    for (part, panel) in [
        (Part::Tooltip, TIP_PANEL),
        (Part::Pin, PIN_PANEL),
        (Part::ActionList, ACTION_PANEL),
    ] {
        let mut shell = framed_screen();
        let point = on_the_medkit(&mut shell);
        match part {
            Part::Tooltip => shell.menu_mut().hover(point, SCREEN),
            Part::Pin => shell.menu_mut().pin_tooltip(Pin {
                at: RowRef {
                    item: Choice::Play,
                    list: ListId(1),
                },
                caption: None,
                tooltip: "A note on the medkit.".into(),
            }),
            Part::ActionList => shell.menu_mut().right_click(point, SCREEN),
        }
        let bare = painted(&mut shell);
        let parts = fills(&bare, colour(panel));
        assert!(!parts.is_empty(), "{part:?}: its panel is painted");
        let under = parts[0].1;
        shell.toasts_mut().set_settings(ToastSettings {
            anchor: Anchor::TopLeft,
            offset: [under.min.x as i16 + 4, under.min.y as i16 + 4],
            ..ToastSettings::default()
        });
        shell.toasts_mut().send(MAGAZINE);

        let shapes = painted(&mut shell);

        let strips = fills(&shapes, strip_fill());
        assert_eq!(strips.len(), 1, "{part:?}: the toast is painted");
        let (strip_at, strip) = strips[0];
        assert!(
            strip.intersects(under),
            "{part:?}: the toast {strip:?} is where the part {under:?} is"
        );
        let last_part = fills(&shapes, colour(panel))
            .iter()
            .map(|(at, _)| *at)
            .max()
            .expect("the part is still painted");
        assert!(
            last_part < strip_at,
            "{part:?}: the part is painted at {last_part}, the toast at {strip_at}"
        );
        let (text_at, _) = text_of(&shapes, MAGAZINE).expect("the toast's text is painted");
        assert!(strip_at < text_at, "{part:?}: the text is over its strip");
    }
}

fn passing_screen() -> ItemLists<Choice> {
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    ItemLists {
        lists: vec![
            list(
                1,
                vec![
                    item("Medkit", Choice::Play, vec![]),
                    item("Bandage", Choice::Settings, vec![]),
                ],
            ),
            list(2, vec![item("Stone", Choice::Quit, vec![])]),
        ],
        back: None,
        bar: vec![crate::key_bar::KeyBarEntry {
            label: "Loot all".to_owned(),
            bindings: vec![Binding::key(Key::R)],
            greyed: false,
            hidden: false,
            action: Choice::Quit,
        }],
        input: InputPassing::PassUnused,
        frame: None,
        prompts: Vec::new(),
    }
}

fn passing_shell() -> UiShell<Cmd, Choice> {
    let mut shell = shell();
    shell.menu_mut().push_lists(passing_screen());
    shell
}

/// Presses and releases through a screen that passes on keys it does not use, as a player
/// would: a drag to another list, a click, the wheel, a key the screen uses and one it passes on.
fn play(shell: &mut UiShell<Cmd, Choice>) -> Vec<(Routing, Vec<MenuEvent<Choice>>)> {
    let left = Input::Mouse(MouseButton::Left);
    let used = Input::Key(Key::R);
    let passed = Input::Key(Key::W);
    let mut log = Vec::new();
    let mut record = |shell: &mut UiShell<Cmd, Choice>, routing| {
        log.push((routing, shell.menu_mut().take_events()));
    };

    cursor_at(shell, MEDKIT);
    let routing = shell.route(left, true, false);
    record(shell, routing);
    cursor_at(shell, [832.0, 72.0]);
    let routing = shell.route(left, false, false);
    record(shell, routing);
    cursor_at(shell, [448.0, 104.0]);
    let routing = shell.route(left, true, false);
    record(shell, routing);
    let routing = shell.route(left, false, false);
    record(shell, routing);
    cursor_at(shell, MEDKIT);
    let routing = shell.on_window_event(&WindowEvent::MouseWheel {
        device_id: DeviceId::dummy(),
        delta: MouseScrollDelta::LineDelta(0.0, -1.0),
        phase: TouchPhase::Moved,
    });
    record(shell, routing);
    for (input, pressed) in [(used, true), (used, false), (passed, true), (passed, false)] {
        let routing = shell.route(input, pressed, false);
        record(shell, routing);
    }
    log
}

#[test]
fn a_toast_over_an_item_changes_no_routing_and_no_event() {
    let mut without = passing_shell();
    let mut with = passing_shell();
    with.toasts_mut().set_settings(ToastSettings {
        anchor: Anchor::TopLeft,
        offset: [MEDKIT[0] as i16 - 8, MEDKIT[1] as i16 - 8],
        ..ToastSettings::default()
    });
    with.toasts_mut().send(MAGAZINE);
    let shapes = painted(&mut with);
    let (strip, ..) = toast_of(&shapes, MAGAZINE);

    let plain = play(&mut without);
    let covered = play(&mut with);

    assert!(
        strip.contains(egui::pos2(MEDKIT[0] as f32, MEDKIT[1] as f32)),
        "the toast {strip:?} covers the medkit"
    );
    assert_eq!(
        covered, plain,
        "the same inputs, the same routing and events"
    );
    let routings: Vec<Routing> = plain.iter().map(|(routing, _)| *routing).collect();
    assert_eq!(
        routings,
        [
            Routing::Menu,
            Routing::Menu,
            Routing::Menu,
            Routing::Menu,
            Routing::Menu,
            Routing::Menu,
            Routing::Menu,
            Routing::Game,
            Routing::Game,
        ]
    );
    assert!(
        plain.iter().any(|(_, events)| !events.is_empty()),
        "the screen reacted to the inputs"
    );
    assert_eq!(with.toasts_mut().showing().collect::<Vec<_>>(), [MAGAZINE]);
}

/// The bounds, as shares of a window of `window` pixels, of the vertices in the strip colour.
fn strip_share(shell: &mut UiShell<Cmd, Choice>, window: [u32; 2]) -> [f32; 4] {
    let frame = shell.ui_frame(window).expect("a toast draws a frame");
    let strip = strip_fill().to_array();
    let vertices: Vec<[f32; 2]> = frame
        .meshes
        .iter()
        .flat_map(|mesh| mesh.vertices.iter())
        .filter(|vertex| vertex.color == strip)
        .map(|vertex| {
            [
                vertex.pos[0] * frame.pixels_per_point / window[0] as f32,
                vertex.pos[1] * frame.pixels_per_point / window[1] as f32,
            ]
        })
        .collect();
    assert!(!vertices.is_empty(), "{window:?}: the strip is drawn");
    let fold = |axis: usize, pick: fn(f32, f32) -> f32, start: f32| {
        vertices.iter().map(|v| v[axis]).fold(start, pick)
    };
    [
        fold(0, f32::min, f32::MAX),
        fold(1, f32::min, f32::MAX),
        fold(0, f32::max, f32::MIN),
        fold(1, f32::max, f32::MIN),
    ]
}

#[test]
fn a_toast_covers_the_same_share_of_a_designed_window_at_every_size() {
    let designed = || {
        let mut shell = shell();
        shell.set_design_size(
            NonZeroU16::new(1920).expect("above zero"),
            NonZeroU16::new(1080).expect("above zero"),
        );
        shell.toasts_mut().send(MAGAZINE);
        shell
    };
    let width = designed().text_width(MAGAZINE, 18.0).expect("a valid size");

    let reference = strip_share(&mut designed(), [1920, 1080]);

    let expected_width = (width + 32.0) / 1920.0;
    assert!(
        (reference[2] - reference[0] - expected_width).abs() < 0.006,
        "{reference:?} is not {expected_width} wide"
    );
    assert!(
        ((reference[0] + reference[2]) / 2.0 - 0.5).abs() < 0.003,
        "{reference:?} is centred"
    );
    assert!(
        (reference[1] - 24.0 / 1080.0).abs() < 0.003,
        "{reference:?} starts 24 points down"
    );
    for window in [[1280, 720], [2560, 1440]] {
        let share = strip_share(&mut designed(), window);

        for (side, (got, want)) in share.iter().zip(&reference).enumerate() {
            assert!(
                (got - want).abs() < 0.006,
                "{window:?} side {side}: {got} of the window, not {want}"
            );
        }
    }
}

#[test]
fn a_message_wider_than_the_window_keeps_its_strip_inside_and_ends_in_an_ellipsis() {
    let long = "W".repeat(300);
    for window in [[1280.0, 720.0], [400.0, 300.0]] {
        let mut shell = shell();
        shell.toasts_mut().send(long.clone());

        let shapes = painted_at(&mut shell, window);

        let all = texts(&shapes);
        assert_eq!(all.len(), 1, "{window:?}: one line of text");
        let text = all[0].1;
        let shown = drawn(text);
        assert!(
            shown.ends_with('…') && shown.starts_with('W') && shown.len() < long.len(),
            "{window:?}: the line is cut with an ellipsis: {shown:?}"
        );
        let (_, strip, _) = strip_around(&shapes, text_rect(text));
        assert!(
            strip.min.x >= 16.0 - 0.01 && strip.max.x <= window[0] - 16.0 + 0.01,
            "{window:?}: the strip {strip:?} is 16 points inside the window"
        );
        assert!(strip.min.y >= 0.0 && strip.max.y <= window[1]);
        assert!(
            strip.width() > window[0] - 32.0 - 40.0,
            "{window:?}: the cut line uses the room there is: {strip:?}"
        );
    }
}

#[test]
fn a_message_that_fits_is_drawn_whole() {
    let mut shell = shell();
    shell.toasts_mut().send(MAGAZINE);

    let shapes = painted(&mut shell);

    let (_, text) = text_of(&shapes, MAGAZINE).expect("the text is painted");
    assert_eq!(drawn(text), MAGAZINE);
}

#[test]
fn an_open_console_draws_after_a_toast_and_the_toast_runs_on() {
    let mut shell = shell();
    shell.toasts_mut().send(MAGAZINE);
    shell.console_mut().open();
    // The console area fades in over wall-clock time, so its fill (20, 20, 30, 180) shows
    // scaled by an opacity that differs from frame to frame: any colour in that ratio.
    let is_console_fill = |c: &[u8; 4]| {
        let scale = f32::from(c[3]) / 180.0;
        c[3] > 0
            && c[3] <= 180
            && [20.0, 20.0, 30.0]
                .iter()
                .zip(c)
                .all(|(full, got)| (full * scale - f32::from(*got)).abs() <= 1.0)
    };

    let frame = shell.ui_frame([1280, 720]).expect("an open console draws");
    shell.toasts_mut().advance(millis(3299));
    let still = shell.toasts_mut().showing().count();
    shell.toasts_mut().advance(millis(1));
    let gone = shell.toasts_mut().showing().count();
    let later = shell.ui_frame([1280, 720]).expect("an open console draws");

    let colours = vertex_colours(&frame);
    let last_strip = colours
        .iter()
        .rposition(|c| *c == strip_fill().to_array())
        .expect("the toast is drawn");
    let first_console = colours
        .iter()
        .position(is_console_fill)
        .expect("the console fill is drawn");
    assert!(
        last_strip < first_console,
        "the toast ends at vertex {last_strip}, the console starts at {first_console}"
    );
    assert_eq!(still, 1, "the toast's time ran on under the console");
    assert_eq!(gone, 0, "and ran out under it");
    assert!(
        !vertex_colours(&later).contains(&strip_fill().to_array()),
        "a toast that ran out under the console is not drawn"
    );
}

#[test]
fn two_toasts_stack_newest_on_top_without_touching_at_every_anchor() {
    use Anchor::{Bottom, BottomLeft, BottomRight, Center, Left, Right, Top, TopLeft, TopRight};
    let anchors = [
        (TopLeft, -1, -1),
        (Top, 0, -1),
        (TopRight, 1, -1),
        (Left, -1, 0),
        (Center, 0, 0),
        (Right, 1, 0),
        (BottomLeft, -1, 1),
        (Bottom, 0, 1),
        (BottomRight, 1, 1),
    ];
    for (anchor, across, down) in anchors {
        let offset = [-across * 40, -down * 24];
        let mut shell = shell();
        shell.toasts_mut().set_settings(ToastSettings {
            anchor,
            offset: [offset[0] as i16, offset[1] as i16],
            ..ToastSettings::default()
        });
        shell.toasts_mut().send(MAGAZINE);
        shell.toasts_mut().send(CALIBER);

        let shapes = painted(&mut shell);

        let (new, ..) = toast_of(&shapes, CALIBER);
        let (old, ..) = toast_of(&shapes, MAGAZINE);
        let what = |part: &str| format!("{anchor:?}: {part}");
        near(
            old.min.y - new.max.y,
            8.0,
            &what("8 points between the strips"),
        );
        assert!(new.min.y < old.min.y, "{}", what("the newest is on top"));
        for strip in [new, old] {
            match across {
                -1 => near(strip.min.x, 40.0, &what("left edges on the left")),
                1 => near(strip.max.x, 1240.0, &what("right edges on the right")),
                _ => near(strip.center().x, 640.0, &what("centres on the middle")),
            }
            assert!(
                strip.min.x >= 16.0 && strip.max.x <= SCREEN[0] - 16.0,
                "{}",
                what("inside the window")
            );
        }
        match down {
            -1 => near(new.min.y, 24.0, &what("the stack starts at the top")),
            1 => near(old.max.y, 696.0, &what("the stack ends at the bottom")),
            _ => near(
                (new.min.y + old.max.y) / 2.0,
                360.0,
                &what("the stack is centred"),
            ),
        }
    }
}

#[test]
fn a_toast_in_a_tiny_window_paints_without_panicking_or_a_non_finite_rect() {
    for window in [[10.0, 10.0], [0.0, 0.0]] {
        let mut shell = shell();
        shell.toasts_mut().send(MAGAZINE);

        let shapes = painted_at(&mut shell, window);

        for shape in &shapes {
            if let Some((rect, _)) = filled(shape) {
                assert!(
                    rect.min.is_finite() && rect.max.is_finite(),
                    "{window:?}: {rect:?}"
                );
            }
            if let egui::Shape::Text(text) = shape {
                assert!(text.pos.is_finite(), "{window:?}: {:?}", text.pos);
            }
        }
    }
}

#[test]
fn an_offset_far_outside_the_window_still_leaves_the_stack_inside_the_inset() {
    use Anchor::{Bottom, BottomLeft, BottomRight, Center, Left, Right, Top, TopLeft, TopRight};
    for anchor in [
        TopLeft,
        Top,
        TopRight,
        Left,
        Center,
        Right,
        BottomLeft,
        Bottom,
        BottomRight,
    ] {
        for offset in [[i16::MAX, i16::MIN], [i16::MIN, i16::MAX]] {
            let mut shell = shell();
            shell.toasts_mut().set_settings(ToastSettings {
                anchor,
                offset,
                ..ToastSettings::default()
            });
            shell.toasts_mut().send(MAGAZINE);
            shell.toasts_mut().send(CALIBER);

            let shapes = painted(&mut shell);

            for message in [MAGAZINE, CALIBER] {
                let (strip, ..) = toast_of(&shapes, message);
                assert!(
                    strip.min.x >= 16.0 - 0.01
                        && strip.min.y >= 16.0 - 0.01
                        && strip.max.x <= SCREEN[0] - 16.0 + 0.01
                        && strip.max.y <= SCREEN[1] - 16.0 + 0.01,
                    "{anchor:?} {offset:?}: {message:?} at {strip:?}"
                );
            }
        }
    }
}

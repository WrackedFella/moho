use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use moho_render_api::Rgba8Image;

use super::*;
use crate::image::{ScreenImageId, ScreenImages};
use crate::lists::{CellIcon, CornerText, Overlay};
use crate::paint_role::GameRole;

const ICON: ScreenImageId = ScreenImageId(7);
const OTHER_ICON: ScreenImageId = ScreenImageId(8);
const GREEN: [u8; 4] = [0, 200, 0, 255];
const RED: [u8; 4] = [200, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 200, 255];
const WORDS: &str = "Stops a bleed";

fn band() -> Rect {
    row([60.0, 56.0], [460.0, 664.0])
}

fn bandage_rect() -> Rect {
    row([100.0, 100.0], [220.0, 220.0])
}

fn crate_rect() -> Rect {
    row([240.0, 100.0], [360.0, 220.0])
}

fn category(n: u32) -> Option<PaintRole> {
    Some(PaintRole::Game(GameRole(n)))
}

fn overlay(image: ScreenImageId, role: Option<PaintRole>) -> Overlay {
    Overlay {
        icon: Some(CellIcon { image, role }),
        text: WORDS.to_owned(),
    }
}

/// A "Bandage" box over `rect` carrying `overlay`.
fn overlaid(rect: Rect, overlay: Overlay) -> CellPaint {
    CellPaint {
        overlay: Some(overlay),
        ..cell(
            rect,
            band(),
            PaintRole::Cell.default_color(),
            1.0,
            Some("Bandage"),
        )
    }
}

/// Opaque white except for one clear pixel.
fn icon_image() -> Rgba8Image {
    let white = [255, 255, 255, 255];
    Rgba8Image::new([2, 2], vec![white, white, white, [255, 255, 255, 0]])
        .expect("pixel count matches the size")
}

/// The images a game uploaded: `ICON` and `OTHER_ICON`.
fn uploaded(ctx: &egui::Context) -> ScreenImages {
    let mut images = ScreenImages::default();
    images.add(ctx, ICON, &icon_image());
    images.add(ctx, OTHER_ICON, &icon_image());
    images
}

fn layers(cells: &[CellPaint]) -> Layers<'_> {
    Layers {
        texts: &[],
        rows: &[],
        selection: None,
        backing: None,
        headers: &[],
        cells,
        greyed: &[],
        marks: &[],
        tooltips: &[],
        bar: &[],
    }
}

/// The images a frame paints with.
#[derive(Clone, Copy)]
enum Images<'a> {
    /// `ICON` and `OTHER_ICON`, uploaded to the frame's own context.
    Uploaded,
    /// The game's images as they stand, kept from frame to frame.
    Kept(&'a ScreenImages),
}

/// The shapes of one frame in paint order, each with the clip rectangle it is painted under.
fn frame(
    cells: &[CellPaint],
    palette: &Palette,
    images: Images<'_>,
) -> Vec<(egui::Rect, egui::Shape)> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(screen(1280.0, 720.0)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        let layers = layers(cells);
        match images {
            Images::Uploaded => {
                paint_layers_with_images(ui.ctx(), palette, &layers, &uploaded(ui.ctx()));
            }
            Images::Kept(images) => paint_layers_with_images(ui.ctx(), palette, &layers, images),
        }
    });
    output.textures_delta.clear();
    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        let mut flat = Vec::new();
        flatten(&clipped.shape, &mut flat);
        shapes.extend(flat.into_iter().map(|s| (clipped.clip_rect, s.clone())));
    }
    shapes
}

/// One frame with the game's images uploaded; the shapes alone.
fn drawn(cells: &[CellPaint], palette: &Palette) -> Vec<egui::Shape> {
    frame(cells, palette, Images::Uploaded)
        .into_iter()
        .map(|(_, shape)| shape)
        .collect()
}

/// The meshes that sample a game's image rather than the font atlas.
fn icons(shapes: &[egui::Shape]) -> Vec<&egui::epaint::Mesh> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some(&**mesh)
            }
            _ => None,
        })
        .collect()
}

fn icon_tints(shapes: &[egui::Shape]) -> Vec<Vec<egui::Color32>> {
    icons(shapes)
        .into_iter()
        .map(|mesh| mesh.vertices.iter().map(|vertex| vertex.color).collect())
        .collect()
}

fn uniform(color: [u8; 4], vertices: usize) -> Vec<egui::Color32> {
    vec![color32(color); vertices]
}

fn position_of(shapes: &[egui::Shape], wanted: impl Fn(&egui::Shape) -> bool) -> Option<usize> {
    shapes.iter().position(wanted)
}

fn text_at(shapes: &[egui::Shape], wanted: &str) -> usize {
    position_of(shapes, |shape| text_string(shape) == Some(wanted))
        .unwrap_or_else(|| panic!("{wanted:?} is not painted: {shapes:?}"))
}

/// The painted text `wanted`: its bounds, its colour and its font size.
fn painted(shapes: &[egui::Shape], wanted: &str) -> (egui::Rect, egui::Color32, f32) {
    let shape = &shapes[text_at(shapes, wanted)];
    let format = &galley_of(shape).expect("a text").job.sections[0].format;
    (
        shape.visual_bounding_rect(),
        format.color,
        format.font_id.size,
    )
}

fn overlap(a: egui::Rect, b: egui::Rect) -> bool {
    a.intersect(b).is_positive()
}

fn fill_at(shapes: &[egui::Shape], rect: Rect, color: [u8; 4]) -> Option<usize> {
    position_of(shapes, |shape| {
        filled(shape) == Some((egui_rect(rect), color32(color)))
    })
}

#[test]
fn the_fill_then_the_name_icon_and_words_draw_over_the_cell_without_touching() {
    let rect = bandage_rect();
    let cells = [overlaid(rect, overlay(ICON, None))];

    let shapes = drawn(&cells, &Palette::default());

    let fill = fill_at(&shapes, rect, PaintRole::CellOverlay.default_color())
        .expect("the see-through fill covers the cell");
    let stroke = position_of(&shapes, |shape| {
        stroked(shape)
            == Some((
                egui_rect(rect),
                color32(PaintRole::Cell.default_color()),
                1.0,
            ))
    })
    .expect("the cell's stroke");
    let name = text_at(&shapes, "Bandage");
    let words = text_at(&shapes, WORDS);
    let icon = position_of(&shapes, |shape| {
        !icons(std::slice::from_ref(shape)).is_empty()
    })
    .expect("the icon");
    assert!(
        fill < stroke,
        "the fill is under the stroke: {fill} {stroke}"
    );
    for (what, at) in [("name", name), ("words", words), ("icon", icon)] {
        assert!(
            stroke < at,
            "the {what} draws over the stroke: {stroke} {at}"
        );
    }
    let (name_rect, name_colour, name_size) = painted(&shapes, "Bandage");
    let (words_rect, words_colour, words_size) = painted(&shapes, WORDS);
    let icon_rect = icons(&shapes)[0].calc_bounds();
    let full = default_fill(PaintRole::CellOverlayText);
    assert_eq!((name_colour, name_size), (full, 12.0), "full strength");
    assert_eq!((words_colour, words_size), (full, 10.0), "full strength");
    assert_eq!(full.a(), 255);
    let cell = egui_rect(rect);
    let drawn_parts = [name_rect, words_rect, icon_rect];
    for part in drawn_parts {
        assert!(cell.contains_rect(part), "{part:?} leaves {cell:?}");
    }
    for (at, a) in drawn_parts.iter().enumerate() {
        for b in &drawn_parts[at + 1..] {
            assert!(!overlap(*a, *b), "{a:?} touches {b:?}");
        }
    }
    let names = shapes
        .iter()
        .filter(|shape| text_string(shape) == Some("Bandage"))
        .count();
    assert_eq!(names, 1, "the name is drawn once, not also in the middle");
}

#[test]
fn an_overlaid_cell_draws_no_corner_texts() {
    let corner = |text: &str| {
        Some(CornerText {
            text: text.to_owned(),
            color: [255, 255, 255, 255],
        })
    };
    let mut with = overlaid(bandage_rect(), overlay(ICON, None));
    with.corners = Corners {
        top_left: corner("A"),
        bottom_right: corner("x14"),
        ..Corners::default()
    };

    let shapes = drawn(&[with], &Palette::default());

    assert!(
        fill_at(
            &shapes,
            bandage_rect(),
            PaintRole::CellOverlay.default_color()
        )
        .is_some(),
        "the overlay is drawn"
    );
    for corner in ["A", "x14"] {
        assert!(
            position_of(&shapes, |shape| text_string(shape) == Some(corner)).is_none(),
            "{corner:?} would run into the name and the words"
        );
    }
}

#[test]
fn an_icon_with_a_role_is_tinted_and_its_clear_parts_stay_clear() {
    let mut palette = Palette::default();
    palette.set(PaintRole::Game(GameRole(1)), GREEN);
    let cells = [overlaid(bandage_rect(), overlay(ICON, category(1)))];

    let shapes = drawn(&cells, &palette);

    let meshes = icons(&shapes);
    assert_eq!(meshes.len(), 1, "one icon: {shapes:?}");
    assert_eq!(
        icon_tints(&shapes),
        [uniform(GREEN, meshes[0].vertices.len())],
        "the role's colour is the image's tint"
    );
    let uvs = meshes[0].vertices.iter().map(|vertex| vertex.uv);
    let (low, high) = uvs.fold(([f32::MAX; 2], [f32::MIN; 2]), |(low, high), uv| {
        (
            [low[0].min(uv.x), low[1].min(uv.y)],
            [high[0].max(uv.x), high[1].max(uv.y)],
        )
    });
    assert_eq!(
        (low, high),
        ([0.0, 0.0], [1.0, 1.0]),
        "the whole image, clear pixels included, is drawn, not a flat square"
    );
    assert_eq!(
        shapes
            .iter()
            .filter(|shape| filled(shape).is_some_and(|(_, fill)| fill == color32(GREEN)))
            .count(),
        0,
        "nothing is filled in the category's colour"
    );
}

#[test]
fn an_icon_without_a_role_keeps_the_images_colours() {
    let mut palette = Palette::default();
    palette.set(PaintRole::Text, GREEN);
    palette.set(PaintRole::CellOverlayText, RED);
    let cells = [overlaid(bandage_rect(), overlay(ICON, None))];

    let shapes = drawn(&cells, &palette);

    let meshes = icons(&shapes);
    assert_eq!(meshes.len(), 1, "one icon: {shapes:?}");
    assert_eq!(
        icon_tints(&shapes),
        [vec![egui::Color32::WHITE; meshes[0].vertices.len()]]
    );
}

#[test]
fn setting_a_role_recolours_only_the_icons_that_name_it() {
    let cells = [
        overlaid(bandage_rect(), overlay(ICON, category(1))),
        overlaid(crate_rect(), overlay(OTHER_ICON, category(2))),
    ];
    let mut palette = Palette::default();
    palette.set(PaintRole::Game(GameRole(1)), GREEN);
    palette.set(PaintRole::Game(GameRole(2)), RED);
    let before = drawn(&cells, &palette);

    palette.set(PaintRole::Game(GameRole(1)), BLUE);
    let after = drawn(&cells, &palette);

    let sides = |shapes: &[egui::Shape]| {
        icons(shapes)
            .iter()
            .map(|mesh| mesh.vertices.len())
            .collect::<Vec<_>>()
    };
    assert_eq!(sides(&before), sides(&after));
    assert_eq!(sides(&before).len(), 2, "two icons: {before:?}");
    let [a, b] = <[usize; 2]>::try_from(sides(&before)).expect("two icons");
    assert_eq!(
        icon_tints(&before),
        [uniform(GREEN, a), uniform(RED, b)],
        "the first frame"
    );
    assert_eq!(
        icon_tints(&after),
        [uniform(BLUE, a), uniform(RED, b)],
        "the next frame: the changed category is new, the other is not"
    );
    for rect in [bandage_rect(), crate_rect()] {
        assert!(
            fill_at(&after, rect, PaintRole::CellOverlay.default_color()).is_some(),
            "the fills do not change"
        );
    }
}

#[test]
fn recolouring_the_fill_role_recolours_every_overlay() {
    let plain = Overlay {
        icon: None,
        text: WORDS.to_owned(),
    };
    let cells = [
        overlaid(bandage_rect(), overlay(ICON, None)),
        overlaid(crate_rect(), plain),
    ];
    let mut palette = Palette::default();
    let tint = [1, 2, 3, 100];
    palette.set(PaintRole::CellOverlay, tint);

    let shapes = drawn(&cells, &palette);

    for rect in [bandage_rect(), crate_rect()] {
        assert!(
            fill_at(&shapes, rect, tint).is_some(),
            "{rect:?} is not filled in the new colour"
        );
        assert!(
            fill_at(&shapes, rect, PaintRole::CellOverlay.default_color()).is_none(),
            "{rect:?} is still filled in the old one"
        );
    }
}

/// The warnings a thread's code logs, each as its fields written out.
#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        write!(self.0, "{}={value:?} ", field.name()).expect("a string takes any write");
    }
}

impl tracing::Subscriber for Warnings {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::WARN {
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0
                .lock()
                .expect("no panic holds the lock")
                .push(fields.0);
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn an_unknown_image_leaves_the_words_and_warns_once() {
    let cells = [
        overlaid(bandage_rect(), overlay(ScreenImageId(404), None)),
        overlaid(crate_rect(), overlay(ScreenImageId(405), None)),
    ];
    let never_added = ScreenImages::default();
    let warnings = Warnings::default();
    let mut frames = Vec::new();

    tracing::subscriber::with_default(warnings.clone(), || {
        for _ in 0..2 {
            let painted = frame(&cells, &Palette::default(), Images::Kept(&never_added));
            frames.push(
                painted
                    .into_iter()
                    .map(|(_, shape)| shape)
                    .collect::<Vec<_>>(),
            );
        }
    });

    for shapes in frames {
        assert!(icons(&shapes).is_empty(), "nothing is drawn for the icon");
        assert!(
            position_of(&shapes, |shape| text_string(shape) == Some(WORDS)).is_some(),
            "the overlay keeps its words: {shapes:?}"
        );
        assert!(
            position_of(&shapes, |shape| text_string(shape) == Some("Bandage")).is_some(),
            "and the name"
        );
    }
    let logged = warnings.0.lock().expect("no panic holds the lock").clone();
    for id in ["404", "405"] {
        let naming = logged.iter().filter(|fields| fields.contains(id)).count();
        assert_eq!(naming, 1, "image {id} is warned about once: {logged:?}");
    }
}

#[test]
fn an_overlay_is_clipped_to_the_grids_band() {
    let rect = bandage_rect();
    let half_scrolled = row([100.0, 160.0], [460.0, 664.0]);
    let cut = CellPaint {
        clip: half_scrolled,
        ..overlaid(rect, overlay(ICON, None))
    };

    let drawn = frame(&[cut], &Palette::default(), Images::Uploaded);

    let shapes: Vec<_> = drawn.iter().map(|(_, shape)| shape.clone()).collect();
    let clip_of = |at: usize| drawn[at].0;
    let fill =
        fill_at(&shapes, rect, PaintRole::CellOverlay.default_color()).expect("the fill is drawn");
    let name = text_at(&shapes, "Bandage");
    let words = text_at(&shapes, WORDS);
    let icon = position_of(&shapes, |shape| {
        !icons(std::slice::from_ref(shape)).is_empty()
    })
    .expect("the icon is drawn");
    for (what, at) in [
        ("fill", fill),
        ("name", name),
        ("words", words),
        ("icon", icon),
    ] {
        assert_eq!(
            clip_of(at),
            egui_rect(half_scrolled),
            "the {what} is cut at the band"
        );
    }
}

#[test]
fn an_overlay_with_no_name_words_or_icon_draws_the_fill_and_stroke_only() {
    let rect = bandage_rect();
    let nothing = CellPaint {
        label: Some(String::new()),
        overlay: Some(Overlay::default()),
        ..cell(rect, band(), PaintRole::Cell.default_color(), 1.0, None)
    };

    let shapes = drawn(&[nothing], &Palette::default());

    assert!(
        fill_at(&shapes, rect, PaintRole::CellOverlay.default_color()).is_some(),
        "the fill is drawn"
    );
    let others: Vec<_> = shapes
        .iter()
        .filter(|shape| filled(shape).is_none_or(|(fill, _)| fill != egui_rect(rect)))
        .filter(|shape| stroked(shape).is_none())
        .filter(|shape| filled(shape).is_none_or(|(fill, _)| fill != screen(1280.0, 720.0)))
        .collect();
    assert_eq!(others.len(), 0, "only the dim, fill and stroke: {others:?}");
}

#[test]
fn an_icon_added_later_stops_the_warning_and_a_removed_one_is_fine_to_ask_for() {
    let warnings = Warnings::default();
    let ctx = egui::Context::default();
    let mut images = ScreenImages::default();

    let (before, added, after_added, removed, warned) =
        tracing::subscriber::with_default(warnings.clone(), || {
            let before = images.texture(ICON);
            images.add(&ctx, ICON, &icon_image());
            let added = images.texture(ICON);
            let after_added = warnings.0.lock().expect("no panic holds the lock").len();
            images.remove(ICON);
            let removed = images.texture(ICON);
            let warned = warnings.0.lock().expect("no panic holds the lock").len();
            (before, added, after_added, removed, warned)
        });

    assert_eq!(before, None);
    assert!(added.is_some());
    assert_eq!(after_added, 1, "asking for an added image does not warn");
    assert_eq!(removed, None);
    assert!(
        warned >= after_added,
        "asking after a remove does not panic"
    );
}

#[test]
fn a_removed_image_warns_again_exactly_once_on_the_next_request() {
    let warnings = Warnings::default();
    let ctx = egui::Context::default();
    let mut images = ScreenImages::default();
    let count = || warnings.0.lock().expect("no panic holds the lock").len();

    let counts = tracing::subscriber::with_default(warnings.clone(), || {
        let _ = images.texture(ICON);
        let unknown = count();
        let _ = images.texture(ICON);
        let asked_twice = count();
        images.add(&ctx, ICON, &icon_image());
        images.remove(ICON);
        let _ = images.texture(ICON);
        let _ = images.texture(ICON);
        [unknown, asked_twice, count()]
    });

    assert_eq!(counts, [1, 1, 2]);
}

#[test]
fn an_icon_whose_image_was_never_added_takes_no_room_from_the_words() {
    let rect = bandage_rect();
    let with_icon = [overlaid(rect, overlay(ScreenImageId(404), None))];
    let without = [overlaid(
        rect,
        Overlay {
            icon: None,
            text: WORDS.to_owned(),
        },
    )];
    let never_added = ScreenImages::default();

    let missing = frame(&with_icon, &Palette::default(), Images::Kept(&never_added));
    let none = drawn(&without, &Palette::default());

    let missing: Vec<_> = missing.into_iter().map(|(_, shape)| shape).collect();
    assert_eq!(
        painted(&missing, WORDS).0,
        painted(&none, WORDS).0,
        "the words sit where they do with no icon"
    );
}

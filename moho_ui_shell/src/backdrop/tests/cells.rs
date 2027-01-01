use super::*;

/// The shapes in paint order, each with the clip rectangle it is painted under.
pub(super) fn clipped_shapes_of(
    size: egui::Rect,
    mut paint: impl FnMut(&egui::Context),
) -> Vec<(egui::Rect, egui::Shape)> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(size),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| paint(ui.ctx()));
    output.textures_delta.clear();
    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        let mut flat = Vec::new();
        flatten(&clipped.shape, &mut flat);
        shapes.extend(flat.into_iter().map(|s| (clipped.clip_rect, s.clone())));
    }
    shapes
}

#[test]
fn paint_menu_strokes_each_cell_and_truncates_its_label_to_the_box() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let long = cell(
        row([100.0, 100.0], [148.0, 148.0]),
        band,
        PaintRole::TextFocused.default_color(),
        2.0,
        Some("Combat rifle with a long barrel"),
    );
    let short = cell(
        row([200.0, 100.0], [248.0, 148.0]),
        band,
        PaintRole::Text.default_color(),
        1.0,
        Some("Ok"),
    );
    let marker = cell(
        row([300.0, 100.0], [348.0, 148.0]),
        band,
        PaintRole::TextFocused.default_color(),
        2.0,
        None,
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            &[long.clone(), short.clone(), marker.clone()],
            &[],
        );
    });

    let strokes: Vec<_> = shapes.iter().filter_map(stroked).collect();
    assert_eq!(
        strokes,
        [
            (
                egui_rect(long.rect),
                color32(PaintRole::TextFocused.default_color()),
                2.0
            ),
            (
                egui_rect(short.rect),
                color32(PaintRole::Text.default_color()),
                1.0
            ),
            (
                egui_rect(marker.rect),
                color32(PaintRole::TextFocused.default_color()),
                2.0
            ),
        ],
        "each box is stroked in its colour and width, with no fill: {shapes:?}"
    );
    let labels: Vec<_> = shapes.iter().filter_map(galley_of).collect();
    assert_eq!(labels.len(), 2, "the marker has no label: {shapes:?}");
    let (long_label, short_label) = (labels[0], labels[1]);
    assert!(long_label.elided, "a label wider than its box is cut short");
    assert!(
        long_label.size().x <= 48.0,
        "the cut label is {} wide in a 48-point box",
        long_label.size().x
    );
    assert!(!short_label.elided, "a label that fits is whole");
    for (galley, color) in [
        (long_label, PaintRole::TextFocused.default_color()),
        (short_label, PaintRole::Text.default_color()),
    ] {
        let format = &galley.job.sections[0].format;
        assert_eq!(format.font_id.size, 14.0, "labels are 14 points");
        assert_eq!(
            format.color,
            color32(color),
            "the label has the box's colour"
        );
    }
    let short_text = shapes
        .iter()
        .find(|shape| text_string(shape) == Some("Ok"))
        .expect("the short label is painted")
        .visual_bounding_rect();
    let box_centre = egui::pos2(224.0, 124.0);
    assert!(
        (short_text.center() - box_centre).length() <= 1.5,
        "the label is centred in its box: {short_text:?}"
    );
}

#[test]
fn a_cell_crossing_the_visible_band_is_clipped_to_it() {
    let window = screen(1280.0, 720.0);
    let first_band = row([60.0, 56.0], [460.0, 664.0]);
    let second_band = row([640.0, 56.0], [1000.0, 300.0]);
    let crossing_the_top = cell(
        row([100.0, 40.0], [148.0, 88.0]),
        first_band,
        PaintRole::Text.default_color(),
        1.0,
        Some("Top"),
    );
    let in_the_second = cell(
        row([700.0, 100.0], [748.0, 148.0]),
        second_band,
        PaintRole::TextFocused.default_color(),
        2.0,
        Some("Beside"),
    );

    let shapes = clipped_shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            &[crossing_the_top.clone(), in_the_second.clone()],
            &[],
        );
    });

    let clip_of = |wanted: egui::Rect| {
        shapes
            .iter()
            .filter(|(_, shape)| stroked(shape).is_some_and(|(rect, ..)| rect == wanted))
            .map(|(clip, _)| *clip)
            .collect::<Vec<_>>()
    };
    let clip_of_text = |wanted: &str| {
        shapes
            .iter()
            .filter(|(_, shape)| text_string(shape) == Some(wanted))
            .map(|(clip, _)| *clip)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        clip_of(egui_rect(crossing_the_top.rect)),
        [egui_rect(first_band)],
        "its stroke is clipped to its grid's band: {shapes:?}"
    );
    assert_eq!(clip_of_text("Top"), [egui_rect(first_band)]);
    assert_eq!(
        clip_of(egui_rect(in_the_second.rect)),
        [egui_rect(second_band)],
        "each box is clipped to its own band"
    );
    assert_eq!(clip_of_text("Beside"), [egui_rect(second_band)]);
    assert_eq!(
        shapes.first().map(|(clip, _)| *clip),
        Some(window),
        "the dim is not clipped to a band"
    );
}

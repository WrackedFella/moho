use super::*;

const MARK: [u8; 4] = [1, 2, 250, 255];

fn palette() -> Palette {
    let mut palette = Palette::default();
    palette.set(PaintRole::SettingChanged, MARK);
    palette
}

/// The centre of each shape painted in the mark colour, as a filled rect or a filled circle.
fn mark_centres(shapes: &[egui::Shape]) -> Vec<egui::Pos2> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == color32(MARK) => Some(rect.rect.center()),
            egui::Shape::Circle(circle) if circle.fill == color32(MARK) => Some(circle.center),
            _ => None,
        })
        .collect()
}

/// The panel: the one filled rect in the panel's colour.
fn panels(shapes: &[egui::Shape]) -> Vec<egui::Rect> {
    shapes
        .iter()
        .filter_map(filled)
        .filter(|(_, fill)| *fill == default_fill(PaintRole::Panel))
        .map(|(rect, _)| rect)
        .collect()
}

fn painted(marks: &[Rect]) -> Vec<egui::Shape> {
    let texts = [label("Play", [0.0, -26.0])];
    let rows = [row([520.0, 300.0], [760.0, 356.0])];
    let palette = palette();
    shapes_of(screen(1280.0, 720.0), |ctx| {
        paint_layers(
            ctx,
            &palette,
            &Layers {
                texts: &texts,
                rows: &rows,
                selection: None,
                backing: None,
                headers: &[],
                cells: &[],
                greyed: &[],
                marks,
                tooltips: &[],
                bar: &[],
            },
        );
    })
    .0
}

#[test]
fn a_mark_does_not_widen_the_panel() {
    let mark = row([506.0, 324.0], [514.0, 332.0]);

    let without = painted(&[]);
    let with = painted(&[mark]);

    let panel = panels(&without);
    assert_eq!(panel.len(), 1, "one panel: {without:?}");
    assert_eq!(
        panels(&with),
        panel,
        "a mark in the margin leaves the panel as it was: {with:?}"
    );
    assert_eq!(mark_centres(&without), [], "no mark, no dot");
    assert_eq!(
        mark_centres(&with),
        [egui::pos2(510.0, 328.0)],
        "one dot, centred on the mark's rect: {with:?}"
    );
    let dot = with
        .iter()
        .position(|shape| !mark_centres(std::slice::from_ref(shape)).is_empty())
        .expect("the dot is painted");
    let panel_at = with
        .iter()
        .position(|shape| {
            filled(shape).is_some_and(|(_, fill)| fill == default_fill(PaintRole::Panel))
        })
        .expect("the panel is painted");
    assert!(panel_at < dot, "the dot is painted over the panel");
}

#[test]
fn a_mark_is_painted_for_each_changed_row() {
    let first = row([506.0, 324.0], [514.0, 332.0]);
    let second = row([506.0, 380.0], [514.0, 388.0]);

    let shapes = painted(&[first, second]);

    assert_eq!(
        mark_centres(&shapes),
        [egui::pos2(510.0, 328.0), egui::pos2(510.0, 384.0)]
    );
}

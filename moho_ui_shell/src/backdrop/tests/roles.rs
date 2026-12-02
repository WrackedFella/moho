use super::*;

#[test]
fn the_default_panel_premultiplies_to_todays_bytes() {
    let palette = Palette::default();
    let [r, g, b, a] = palette.color(PaintRole::Panel);
    let [dim_r, dim_g, dim_b, dim_a] = palette.color(PaintRole::Dim);

    let panel = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    let dim = egui::Color32::from_rgba_unmultiplied(dim_r, dim_g, dim_b, dim_a);

    assert_eq!(
        panel,
        egui::Color32::from_rgba_premultiplied(15, 15, 23, 240)
    );
    assert_eq!(dim, egui::Color32::from_rgba_premultiplied(0, 0, 0, 153));
}

#[test]
fn the_key_bar_panel_defaults_to_the_menu_panel() {
    let palette = Palette::default();

    assert_eq!(palette.color(PaintRole::KeyBarPanel), [16, 16, 24, 240]);
    assert_eq!(
        palette.color(PaintRole::KeyBarPanel),
        palette.color(PaintRole::Panel)
    );
}

#[test]
fn each_role_a_paint_reads_takes_its_own_colour() {
    let size = [1280.0, 720.0];
    let mut stack = bar_stack(2);
    stack.set_bar({
        let mut bar = stack.top().expect("a screen").bar.clone();
        bar[1].greyed = true;
        bar
    });
    let colours = [
        (PaintRole::Dim, [5, 6, 7, 200]),
        (PaintRole::Panel, [8, 9, 10, 250]),
        (PaintRole::KeyBarPanel, [11, 12, 13, 255]),
        (PaintRole::KeyBarEntry, [14, 15, 16, 255]),
        (PaintRole::KeyBarEntryGreyed, [17, 18, 19, 255]),
    ];
    for (role, color) in colours {
        stack.palette_mut().set(role, color);
    }
    let bar = stack.bar_cells(size);
    let rows = [row([520.0, 300.0], [760.0, 356.0])];

    let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_menu(ctx, stack.palette(), &[], &rows, &[], &bar);
    });

    assert_eq!(bar[0].color, [14, 15, 16, 255], "an enabled entry");
    assert_eq!(bar[1].color, [17, 18, 19, 255], "a greyed entry");
    assert_eq!(
        filled(&shapes[0]).map(|f| f.1),
        Some(color32([5, 6, 7, 200]))
    );
    assert_eq!(fills_of(&shapes, [8, 9, 10, 250]).len(), 1, "the panel");
    assert_eq!(
        fills_of(&shapes, [11, 12, 13, 255]).len(),
        1,
        "the bar panel"
    );
    let strokes: Vec<_> = shapes.iter().filter_map(stroked).map(|s| s.1).collect();
    assert_eq!(
        strokes,
        [color32([14, 15, 16, 255]), color32([17, 18, 19, 255])],
        "each entry's box is stroked in its own role"
    );
}

use super::*;

#[test]
fn the_bar_panel_is_one_fill_after_the_menu_panel_and_cells_around_the_entries() {
    let window = screen(1280.0, 720.0);
    let size = [1280.0, 720.0];
    let bar = bar_stack(6).bar_cells(size);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let grid_cell = cell(
        row([100.0, 100.0], [148.0, 148.0]),
        band,
        PaintRole::Cell.default_color(),
        1.0,
        Some("Ok"),
    );
    let texts = [label("Play", [0.0, -56.0])];
    let rows = [row([520.0, 300.0], [760.0, 356.0])];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &bar_palette(),
            &texts,
            &rows,
            std::slice::from_ref(&grid_cell),
            &bar,
        );
    });

    let bar_panels = fills_of(&shapes, BAR_FILL);
    let menu_panels = fills_of(&shapes, PaintRole::Panel.default_color());
    assert_eq!(bar_panels.len(), 1, "{shapes:?}");
    assert_eq!(menu_panels.len(), 1, "{shapes:?}");
    let (at, panel) = bar_panels[0];
    assert_eq!(
        panel,
        egui::Rect::from_min_max(egui::pos2(48.0, 664.0), egui::pos2(1232.0, 720.0)),
        "the entries grown by the margin, from the band's top down"
    );
    for cell in &bar {
        assert!(panel.contains_rect(egui_rect(cell.rect)), "{:?}", cell.rect);
    }
    let cell_stroke = shapes
        .iter()
        .position(|shape| {
            stroked(shape).is_some_and(|(rect, ..)| rect == egui_rect(grid_cell.rect))
        })
        .expect("the grid cell is stroked");
    let first_entry = shapes
        .iter()
        .position(|shape| stroked(shape).is_some_and(|(rect, ..)| rect == egui_rect(bar[0].rect)))
        .expect("the first entry is stroked");
    assert!(
        menu_panels[0].0 < cell_stroke,
        "the menu panel is under the cells"
    );
    assert!(cell_stroke < at, "the bar panel is after the cells");
    assert!(at < first_entry, "the entries are on their panel");
}

#[test]
fn the_bar_panel_never_reaches_above_the_band_the_screens_keep_clear() {
    for size in [[1280.0, 720.0], [1920.0, 1080.0], [800.0, 600.0]] {
        let bar = bar_stack(6).bar_cells(size);

        let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
            paint_menu(ctx, &bar_palette(), &[], &[], &[], &bar);
        });

        let panels = fills_of(&shapes, BAR_FILL);
        assert_eq!(panels.len(), 1, "{size:?}");
        assert!(
            panels[0].1.top() >= size[1] - 56.0,
            "{size:?}: panel {:?} covers the content above the band",
            panels[0].1
        );
        for cell in &bar {
            assert!(panels[0].1.contains_rect(egui_rect(cell.rect)), "{size:?}");
        }
    }
}

#[test]
fn an_empty_bar_paints_no_bar_panel() {
    let window = screen(1280.0, 720.0);
    let texts = [label("Play", [0.0, -56.0])];
    let rows = [row([520.0, 300.0], [760.0, 356.0])];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &bar_palette(), &texts, &rows, &[], &[]);
    });

    assert_eq!(fills_of(&shapes, BAR_FILL), []);
    assert_eq!(fills_of(&shapes, PaintRole::Panel.default_color()).len(), 1);
}

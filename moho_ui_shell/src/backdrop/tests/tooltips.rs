use super::*;

#[test]
fn tooltip_texts_do_not_widen_the_menu_panel() {
    const TIP_FILL: [u8; 4] = [7, 8, 9, 255];
    let size = [1280.0, 720.0];
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let grid_cell = cell(
        row([100.0, 100.0], [148.0, 148.0]),
        band,
        PaintRole::Cell.default_color(),
        1.0,
        Some("Ok"),
    );
    let rows = [row([520.0, 300.0], [760.0, 356.0])];
    let bar = bar_stack(2).bar_cells(size);
    let tip = crate::tooltip::TooltipPaint {
        panel: row([900.0, 300.0], [1100.0, 356.0]),
        texts: vec![ScreenText {
            text: "Tip".to_owned(),
            anchor: Anchor::Left,
            offset: [908.0, 328.0 - 360.0],
            size: 18.0,
            color: PaintRole::TooltipText.default_color(),
            clip: None,
        }],
    };
    let mut palette = bar_palette();
    palette.set(PaintRole::TooltipPanel, TIP_FILL);

    let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_screen(
            ctx,
            &palette,
            &[],
            &rows,
            std::slice::from_ref(&grid_cell),
            std::slice::from_ref(&tip),
            &bar,
        );
    });

    let menu_panels = fills_of(&shapes, PaintRole::Panel.default_color());
    assert_eq!(menu_panels.len(), 1, "{shapes:?}");
    assert_eq!(
        menu_panels[0].1,
        egui::Rect::from_min_max(egui::pos2(504.0, 284.0), egui::pos2(776.0, 372.0)),
        "the menu panel is the row grown by the margin, not stretched to the tooltip"
    );
    let tip_panels = fills_of(&shapes, TIP_FILL);
    assert_eq!(tip_panels.len(), 1, "{shapes:?}");
    assert_eq!(
        tip_panels[0].1,
        egui_rect(tip.panel),
        "the tooltip's panel is painted as placed"
    );
    let at = |wanted: &dyn Fn(&egui::Shape) -> bool, what: &str| {
        shapes
            .iter()
            .position(wanted)
            .unwrap_or_else(|| panic!("{what} is not painted"))
    };
    let cell_stroke = at(
        &|shape| stroked(shape).is_some_and(|(rect, ..)| rect == egui_rect(grid_cell.rect)),
        "the grid cell",
    );
    let tip_text = at(
        &|shape| text_string(shape) == Some("Tip"),
        "the tooltip text",
    );
    let first_entry = at(
        &|shape| stroked(shape).is_some_and(|(rect, ..)| rect == egui_rect(bar[0].rect)),
        "the first bar entry",
    );
    let bar_panel = fills_of(&shapes, BAR_FILL)[0].0;
    assert!(
        cell_stroke < tip_panels[0].0,
        "the tooltip is over the cells"
    );
    assert!(tip_panels[0].0 < tip_text, "the text is on its panel");
    assert!(tip_text < bar_panel, "the key bar is over the tooltip");
    assert!(bar_panel < first_entry);
}

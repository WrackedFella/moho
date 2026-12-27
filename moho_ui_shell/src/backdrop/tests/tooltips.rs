use super::*;

#[test]
fn a_tooltips_bars_paint_over_its_panel_as_track_then_fill_then_spans() {
    use crate::tooltip::{BarPaint, Fill};

    const TRACK: [u8; 4] = [11, 11, 11, 255];
    const FILL: [u8; 4] = [22, 22, 22, 255];
    const SPAN: [u8; 4] = [33, 33, 33, 255];
    let size = [1280.0, 720.0];
    let fill = |min, max, color| Fill {
        rect: row(min, max),
        color,
    };
    let tip = crate::tooltip::TooltipPaint {
        role: PaintRole::TooltipPanel,
        panel: row([900.0, 300.0], [1100.0, 356.0]),
        texts: Vec::new(),
        bars: vec![BarPaint {
            track: fill([960.0, 320.0], [1080.0, 328.0], TRACK),
            fill: fill([960.0, 320.0], [1020.0, 328.0], FILL),
            spans: vec![fill([1020.0, 320.0], [1032.0, 328.0], SPAN)],
            marks: Vec::new(),
        }],
    };

    let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_screen(
            ctx,
            &Palette::default(),
            &[],
            &[],
            &[],
            std::slice::from_ref(&tip),
            &[],
        );
    });

    let panel = fills_of(&shapes, PaintRole::TooltipPanel.default_color());
    let track = fills_of(&shapes, TRACK);
    let filled = fills_of(&shapes, FILL);
    let span = fills_of(&shapes, SPAN);
    assert_eq!(panel.len(), 1, "{shapes:?}");
    assert_eq!(track.len(), 1, "{shapes:?}");
    assert_eq!(filled.len(), 1, "{shapes:?}");
    assert_eq!(span.len(), 1, "{shapes:?}");
    assert_eq!(track[0].1, egui_rect(tip.bars[0].track.rect));
    assert_eq!(filled[0].1, egui_rect(tip.bars[0].fill.rect));
    assert_eq!(span[0].1, egui_rect(tip.bars[0].spans[0].rect));
    assert!(
        panel[0].0 < track[0].0 && track[0].0 < filled[0].0 && filled[0].0 < span[0].0,
        "the panel, then the track, the fill over it, then the span"
    );
}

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
        role: PaintRole::TooltipPanel,
        panel: row([900.0, 300.0], [1100.0, 356.0]),
        texts: vec![ScreenText {
            text: "Tip".to_owned(),
            anchor: Anchor::Left,
            offset: [908.0, 328.0 - 360.0],
            size: 18.0,
            color: PaintRole::TooltipText.default_color(),
            clip: None,
        }],
        bars: Vec::new(),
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

#[test]
fn the_pin_fills_with_pinned_panel_and_hover_tooltips_with_tooltip_panel() {
    const TIP_FILL: [u8; 4] = [7, 8, 9, 255];
    const PIN_FILL: [u8; 4] = [70, 80, 90, 255];
    let size = [1280.0, 720.0];
    let hover = crate::tooltip::TooltipPaint {
        role: PaintRole::TooltipPanel,
        panel: row([100.0, 100.0], [300.0, 156.0]),
        texts: Vec::new(),
        bars: Vec::new(),
    };
    let pin = crate::tooltip::TooltipPaint {
        role: PaintRole::PinnedPanel,
        panel: row([900.0, 300.0], [1100.0, 356.0]),
        texts: Vec::new(),
        bars: Vec::new(),
    };
    let tips = [hover.clone(), pin.clone()];
    let mut palette = Palette::default();
    palette.set(PaintRole::TooltipPanel, TIP_FILL);
    palette.set(PaintRole::PinnedPanel, PIN_FILL);

    let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_screen(ctx, &palette, &[], &[], &[], &tips, &[]);
    });
    let (plain, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_screen(ctx, &Palette::default(), &[], &[], &[], &tips, &[]);
    });

    let hover_panels = fills_of(&shapes, TIP_FILL);
    let pin_panels = fills_of(&shapes, PIN_FILL);
    assert_eq!(hover_panels.len(), 1, "{shapes:?}");
    assert_eq!(hover_panels[0].1, egui_rect(hover.panel));
    assert_eq!(pin_panels.len(), 1, "{shapes:?}");
    assert_eq!(pin_panels[0].1, egui_rect(pin.panel));
    assert_eq!(
        fills_of(&plain, PaintRole::TooltipPanel.default_color()).len(),
        2,
        "unset, the pin looks like a tooltip: {plain:?}"
    );
}

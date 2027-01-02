use super::*;
use crate::menu::MenuItem;
use crate::settings::{EngineSetting, EngineSettings};

#[test]
fn paint_menu_paints_a_window_wide_dim_then_the_panel_then_the_texts() {
    let window = screen(1280.0, 720.0);
    let texts = [label("Play", [0.0, -56.0]), label("Quit", [0.0, 0.0])];
    let rows = [Rect {
        min: [520.0, 300.0],
        max: [760.0, 356.0],
    }];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
    });

    assert_eq!(shapes.len(), 4, "dim, panel and two texts: {shapes:?}");
    let (dim_rect, dim_fill) = filled(&shapes[0]).expect("the dim is a filled rect first");
    assert_eq!(dim_rect, window, "the dim covers the whole window");
    assert_eq!(
        dim_fill,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 153)
    );
    let (panel_rect, panel_fill) = filled(&shapes[1]).expect("the panel is a filled rect second");
    assert_eq!(
        panel_fill,
        egui::Color32::from_rgba_unmultiplied(16, 16, 24, 240)
    );
    assert!(window.contains_rect(panel_rect), "{panel_rect:?}");
    assert!(
        panel_rect.contains_rect(egui::Rect::from_min_max(
            egui::pos2(520.0, 300.0),
            egui::pos2(760.0, 356.0)
        )),
        "the panel holds the row: {panel_rect:?}"
    );
    assert_eq!(text_string(&shapes[2]), Some("Play"));
    assert_eq!(text_string(&shapes[3]), Some("Quit"));
}

#[test]
fn a_screen_with_no_rows_or_title_draws_the_dim_and_no_panel() {
    let window = screen(1280.0, 720.0);

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &[], &[], &[], &[]);
    });

    assert_eq!(shapes.len(), 1, "only the dim: {shapes:?}");
    let (rect, fill) = filled(&shapes[0]).expect("the dim is a filled rect");
    assert_eq!(rect, window);
    assert_eq!(fill, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 153));
}

fn settings_values() -> EngineSettings {
    EngineSettings {
        mouse_sensitivity: 2.5,
        mouse_smoothing: false,
        invert_mouse_y: false,
        master_volume: 10.0,
        sound_effect_volume: 8.0,
        music_volume: 6.0,
        ui_volume: 7.0,
        shadow_quality: 3,
        ssao_quality: 3,
        effects_quality: 3,
        scatter_quality: 3,
        window_mode: moho_core::prefs::WindowMode::Windowed,
        resolution: (1920, 1080),
    }
}

fn settings_screen() -> MenuScreen<()> {
    let mut items: Vec<MenuItem<()>> = EngineSetting::ALL
        .into_iter()
        .map(MenuItem::Setting)
        .collect();
    items.push(MenuItem::Apply);
    items.push(MenuItem::Button {
        label: "Back".to_owned(),
        action: (),
        greyed: false,
    });
    MenuScreen {
        title: Some("Settings".to_owned()),
        items,
        back: Some(()),
        settings: Some(settings_values()),
        bar: Vec::new(),
    }
}

fn controls_screen() -> MenuScreen<()> {
    let items = (0..30)
        .map(|index| MenuItem::Control {
            label: format!("Action {index:02}"),
            action: (),
            slots: [None, None],
            note: None,
            chevron: None,
            mode: None,
            changed: false,
        })
        .collect();
    MenuScreen {
        title: Some("Controls".to_owned()),
        items,
        back: Some(()),
        settings: None,
        bar: Vec::new(),
    }
}

fn rects_of(shapes: &[egui::Shape]) -> Vec<(egui::Rect, egui::Color32)> {
    shapes.iter().filter_map(filled).collect()
}

#[test]
fn rows_and_texts_wholly_outside_the_window_draw_the_dim_and_no_panel() {
    let window = screen(1280.0, 720.0);
    let rows = [row([5000.0, 100.0], [5240.0, 156.0])];
    let texts = [label("Far", [6000.0, 0.0])];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
    });
    let (row_only, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &[], &rows, &[], &[]);
    });

    for shapes in [shapes, row_only] {
        let fills = rects_of(&shapes);
        assert_eq!(fills.len(), 1, "only the dim is filled: {fills:?}");
        assert_eq!(fills[0].0, window);
    }
}

#[test]
fn rows_without_texts_get_a_panel_of_the_rows_grown_by_the_margin() {
    let window = screen(1280.0, 720.0);
    let rows = [
        row([520.0, 300.0], [760.0, 356.0]),
        row([520.0, 356.0], [760.0, 412.0]),
    ];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &[], &rows, &[], &[]);
    });

    let fills = rects_of(&shapes);
    assert_eq!(fills.len(), 2, "{fills:?}");
    assert_eq!(
        fills[1].0,
        egui::Rect::from_min_max(egui::pos2(504.0, 284.0), egui::pos2(776.0, 428.0))
    );
}

#[test]
fn texts_without_rows_get_a_panel_of_the_texts_grown_by_the_margin() {
    let window = screen(1280.0, 720.0);
    let texts = [label("Play", [0.0, -56.0]), label("Settings", [0.0, 0.0])];
    let mut painted = Vec::new();
    shapes_of(window, |ctx| painted = crate::text::paint(ctx, &texts));
    let union = painted
        .iter()
        .copied()
        .reduce(egui::Rect::union)
        .expect("two texts");

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &texts, &[], &[], &[]);
    });

    let fills = rects_of(&shapes);
    assert_eq!(fills.len(), 2, "{fills:?}");
    assert_eq!(fills[1].0, union.expand(16.0));
}

#[test]
fn a_zero_size_window_draws_no_panel_and_does_not_panic() {
    let window = screen(0.0, 0.0);
    let rows = [row([520.0, 300.0], [760.0, 356.0])];
    let texts = [label("Play", [0.0, 0.0])];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
    });

    let panels = rects_of(&shapes)
        .into_iter()
        .filter(|(_, fill)| *fill == default_fill(PaintRole::Panel))
        .count();
    assert_eq!(panels, 0, "{shapes:?}");
}

#[test]
fn a_panel_never_extends_past_any_side_of_the_window() {
    let window = screen(1280.0, 720.0);
    let rows = [
        row([0.0, 0.0], [1280.0, 56.0]),
        row([0.0, 664.0], [1280.0, 720.0]),
    ];

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(ctx, &Palette::default(), &[], &rows, &[], &[]);
    });

    let fills = rects_of(&shapes);
    assert_eq!(fills.len(), 2, "{fills:?}");
    assert_eq!(fills[1].0, window, "the panel is clamped to the window");
}

#[test]
fn short_labels_on_wide_rows_still_get_a_panel_as_wide_as_the_row_column() {
    let size = [1280.0, 720.0];
    let mut stack = MenuStack::new();
    stack.push(MenuScreen {
        title: None,
        items: ["A", "B"]
            .map(|label| MenuItem::Button {
                label: label.to_owned(),
                action: (),
                greyed: false,
            })
            .to_vec(),
        back: None,
        settings: None,
        bar: Vec::new(),
    });
    let texts = stack.texts(size);
    let rows = stack.visible_rows(size);

    let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
        paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
    });

    let panel = rects_of(&shapes).get(1).expect("a panel").0;
    assert!(
        panel.width() >= 240.0 + 32.0,
        "the panel is {} wide",
        panel.width()
    );
}

#[test]
fn the_panel_spans_only_the_rows_in_view_on_a_long_controls_screen() {
    let size = [1280.0, 720.0];
    let window = screen(size[0], size[1]);
    for scrolled_to_end in [false, true] {
        let mut stack = MenuStack::new();
        stack.push(controls_screen());
        let _ = stack.texts(size);
        if scrolled_to_end {
            stack.scroll(1000.0, [0.0, 0.0], size);
        }
        let texts = stack.texts(size);
        let rows = stack.visible_rows(size);
        let mut painted = Vec::new();
        shapes_of(window, |ctx| painted = crate::text::paint(ctx, &texts));
        // A row band is 32 tall around its text, well inside the margin, so the panel's
        // height tracks the texts in view unless rows out of view are included.
        let in_view = painted
            .into_iter()
            .reduce(egui::Rect::union)
            .expect("texts in view")
            .expand(16.0)
            .intersect(window);

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
        });

        let panel = rects_of(&shapes).get(1).expect("a panel").0;
        // A row band reaches a few points past its text, so allow that much slack.
        assert!(
            panel.top() >= in_view.top() - 8.0 && panel.bottom() <= in_view.bottom() + 8.0,
            "scrolled to end {scrolled_to_end}: panel {panel:?}, texts in view {in_view:?}"
        );
    }
}

#[test]
fn the_panel_holds_every_row_text() {
    let windows = [
        [1280.0, 720.0],
        [1920.0, 1080.0],
        // 1920 by 1080 pixels at 125 %: layout sees points only.
        [1536.0, 864.0],
    ];
    for size in windows {
        for (name, build) in [
            ("settings", settings_screen as fn() -> MenuScreen<()>),
            ("controls", controls_screen),
        ] {
            for scrolled_to_end in [false, true] {
                let mut stack = MenuStack::new();
                stack.push(build());
                // Laying out once records the window size the wheel scrolls by.
                let _ = stack.texts(size);
                if scrolled_to_end {
                    stack.scroll(1000.0, [0.0, 0.0], size);
                }
                let texts = stack.texts(size);
                let rows = stack.visible_rows(size);
                let case = format!("{name} on {size:?}, scrolled to end {scrolled_to_end}");

                let (shapes, _) = shapes_of(screen(size[0], size[1]), |ctx| {
                    paint_menu(ctx, &Palette::default(), &texts, &rows, &[], &[]);
                });

                let panel = shapes
                    .get(1)
                    .and_then(filled)
                    .unwrap_or_else(|| panic!("{case}: no panel in {shapes:?}"))
                    .0;
                let held: Vec<&egui::Shape> = shapes
                    .iter()
                    .filter(|shape| matches!(shape, egui::Shape::Text(_)))
                    .collect();
                assert_eq!(held.len(), texts.len(), "{case}: every text is painted");
                for shape in held {
                    let text = shape.visual_bounding_rect();
                    assert!(
                        panel.contains_rect(text),
                        "{case}: {:?} at {text:?} is outside the panel {panel:?}",
                        text_string(shape)
                    );
                }
            }
        }
    }
}

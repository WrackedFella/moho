use super::*;

fn dim_colour() -> [u8; 4] {
    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 153).to_array()
}

fn panel_colour() -> [u8; 4] {
    egui::Color32::from_rgba_unmultiplied(16, 16, 24, 240).to_array()
}

#[test]
fn the_backdrop_is_drawn_on_every_frame_a_menu_is_open() {
    let mut shell = menu_shell();
    shell.set_texts(vec![ammo()]).expect("valid texts");
    let first = shell.ui_frame([1280, 720]).expect("an open menu draws");
    shell
        .set_texts(vec![ScreenText {
            text: "29 / 30".to_owned(),
            ..ammo()
        }])
        .expect("valid texts");

    let second = shell.ui_frame([1280, 720]).expect("an open menu draws");

    for (name, frame) in [("first", &first), ("second", &second)] {
        let colours = vertex_colours(frame);
        assert!(colours.contains(&dim_colour()), "{name} frame has no dim");
        assert!(
            colours.contains(&panel_colour()),
            "{name} frame has no panel"
        );
    }
}

fn selection_colour() -> [u8; 4] {
    egui::Color32::from_rgba_unmultiplied(90, 140, 230, 90).to_array()
}

#[test]
fn a_selected_row_is_filled_in_the_selection_colour_over_the_panel() {
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: String::new().into(),
            layout: ListLayout::Rows,
            rows: vec![
                item("Medkit", Choice::Play, vec![]),
                item("Bandage", Choice::Settings, vec![]),
            ],
        }],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    });
    let unselected = shell.ui_frame([1280, 720]).expect("an open menu draws");

    shell
        .menu_mut()
        .click([640.0, 104.0], [1280.0, 720.0], false);
    let selected = shell.ui_frame([1280, 720]).expect("an open menu draws");

    let before = vertex_colours(&unselected);
    let after = vertex_colours(&selected);
    assert!(
        !before.contains(&selection_colour()),
        "nothing is selected yet"
    );
    let panel = after.iter().position(|c| *c == panel_colour());
    let fill = after.iter().position(|c| *c == selection_colour());
    assert!(panel.is_some(), "the panel is drawn");
    assert!(fill.is_some(), "the selected row has no fill");
    assert!(panel < fill, "the fill is drawn after the panel");
    let focused_text = after
        .iter()
        .position(|c| *c == crate::PaintRole::TextFocused.default_color());
    assert!(
        focused_text.is_some(),
        "the focused row's label is drawn in its role"
    );
    assert!(fill < focused_text, "the fill is drawn under the label");
}

#[test]
fn popping_the_last_screen_draws_no_dim_and_keeps_game_text() {
    let mut shell = menu_shell();
    shell.set_texts(vec![ammo()]).expect("valid texts");
    let open = shell.ui_frame([1280, 720]).expect("an open menu draws");
    shell.set_texts(vec![ammo()]).expect("valid texts");
    shell.menu_mut().pop();
    let mut fresh = self::shell();
    fresh.set_texts(vec![ammo()]).expect("valid texts");

    let closed = shell.ui_frame([1280, 720]).expect("game text draws");

    assert!(
        vertex_colours(&open).contains(&dim_colour()),
        "the open menu drew no dim"
    );
    let colours = vertex_colours(&closed);
    assert!(!colours.contains(&dim_colour()), "a dim is left behind");
    assert!(!colours.contains(&panel_colour()), "a panel is left behind");
    let expected = fresh.ui_frame([1280, 720]).expect("game text draws");
    // The uv coordinates depend on the font atlas, which the open menu's glyphs grew.
    let placed = |frame: &UiFrame| -> Vec<([f32; 2], [u8; 4])> {
        frame
            .meshes
            .iter()
            .flat_map(|m| m.vertices.iter().map(|v| (v.pos, v.color)))
            .collect()
    };
    let drawn = placed(&closed);
    assert!(!drawn.is_empty(), "the game text is not drawn");
    assert!(
        drawn
            .iter()
            .any(|(_, color)| *color == [255, 255, 255, 255]),
        "no white text vertices"
    );
    assert_eq!(drawn, placed(&expected), "the game text draws as before");
}

#[test]
fn the_console_draws_after_the_menu_backdrop() {
    let mut shell = menu_shell();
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

    let frame = shell.ui_frame([1280, 720]).expect("an open menu draws");

    let colours = vertex_colours(&frame);
    let last_backdrop = colours
        .iter()
        .rposition(|c| *c == dim_colour() || *c == panel_colour())
        .expect("the menu backdrop is drawn");
    let first_console = colours
        .iter()
        .position(is_console_fill)
        .expect("the console fill is drawn");
    assert!(
        last_backdrop < first_console,
        "backdrop ends at vertex {last_backdrop}, console starts at {first_console}"
    );
}

fn flat_shapes(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat_shapes(s, out)),
        egui::Shape::Noop => {}
        other => out.push(other.clone()),
    }
}

#[test]
fn tooltip_panels_hold_their_painted_text() {
    const PANEL: [u8; 4] = [7, 8, 9, 255];
    let tipped = |label: &str, item: Choice| ListRow {
        tooltip: Some("Stops bleeding while it is worn, wide as it is.".into()),
        compared: Some(crate::tooltip::Compared {
            caption: "Equipped (primary)".to_owned(),
            tooltip: "WWWW iiii Gauze".into(),
        }),
        ..self::item(label, item, vec![])
    };
    let list = |id, rows| ItemList {
        id: ListId(id),
        header: String::new().into(),
        layout: ListLayout::Rows,
        rows,
    };
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![
            list(1, vec![tipped("Medkit", Choice::Play)]),
            list(2, vec![self::item("Stone", Choice::Quit, vec![])]),
        ],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    });
    shell
        .menu_mut()
        .palette_mut()
        .set(crate::paint_role::PaintRole::TooltipPanel, PANEL);
    shell
        .menu_mut()
        .hover(MEDKIT.map(|c| c as f32), [1280.0, 720.0]);
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 720.0),
        )),
        ..egui::RawInput::default()
    };

    let mut output = ctx.run_ui(input, |ui| shell.paint(ui.ctx()));
    output.textures_delta.clear();

    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        flat_shapes(&clipped.shape, &mut shapes);
    }
    let fill = egui::Color32::from_rgba_unmultiplied(PANEL[0], PANEL[1], PANEL[2], PANEL[3]);
    let panels: Vec<egui::Rect> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
            _ => None,
        })
        .collect();
    let painted: Vec<(String, egui::Rect)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => {
                Some((text.galley.job.text.clone(), shape.visual_bounding_rect()))
            }
            _ => None,
        })
        .filter(|(text, _)| {
            [
                "Stops bleeding while it is worn, wide as it is.",
                "Equipped (primary)",
                "WWWW iiii Gauze",
            ]
            .contains(&text.as_str())
        })
        .collect();
    assert_eq!(panels.len(), 2, "a panel for each tooltip: {panels:?}");
    assert_eq!(painted.len(), 3, "the row's line, the caption and its line");
    for (text, rect) in &painted {
        let holders = panels
            .iter()
            .filter(|panel| panel.contains_rect(*rect))
            .count();
        assert_eq!(holders, 1, "{text:?} at {rect:?} is in one of {panels:?}");
    }
    for panel in &panels {
        assert!(
            painted.iter().any(|(_, rect)| panel.contains_rect(*rect)),
            "{panel:?} holds no text"
        );
    }
}

#[test]
fn a_changed_settings_row_paints_one_dot_left_of_it_until_it_is_set_back() {
    const MARK: [u8; 4] = [1, 2, 250, 255];
    const SIZE: [f32; 2] = [1280.0, 720.0];
    let settings = EngineSettings {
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
    };
    let screen = MenuScreen {
        items: vec![
            MenuItem::Setting(EngineSetting::MusicVolume),
            MenuItem::Apply,
        ],
        settings: Some(settings),
        ..MenuScreen::default()
    };
    let row = crate::menu::layout(&screen, SIZE)[0];
    let mut shell = shell();
    shell.menu_mut().push(screen);
    shell
        .menu_mut()
        .palette_mut()
        .set(crate::paint_role::PaintRole::SettingChanged, MARK);
    let fill = egui::Color32::from_rgba_unmultiplied(MARK[0], MARK[1], MARK[2], MARK[3]);
    let dots = |shell: &mut UiShell<Cmd, Choice>| -> Vec<egui::Pos2> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SIZE[0], SIZE[1]),
            )),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| shell.paint(ui.ctx()));
        output.textures_delta.clear();
        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            flat_shapes(&clipped.shape, &mut shapes);
        }
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.fill == fill => Some(circle.center),
                _ => None,
            })
            .collect()
    };

    let before = dots(&mut shell);
    shell.route(Input::Key(Key::ArrowRight), true, false);
    let changed = dots(&mut shell);
    shell.route(Input::Key(Key::ArrowLeft), true, false);
    let set_back = dots(&mut shell);

    assert_eq!(before, []);
    assert_eq!(changed.len(), 1, "one dot for the one changed row");
    assert!(changed[0].x < row.min[0], "the dot is left of the row");
    assert_eq!(changed[0].y, (row.min[1] + row.max[1]) / 2.0);
    assert_eq!(set_back, [], "set back, the dot is gone");
}

#[test]
fn a_framed_grid_is_painted_with_its_gridlines_and_fills_over_the_wells() {
    use crate::lists::{Frame, GridCell, GridPos};
    let mut shell = shell();
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: String::new().into(),
            layout: ListLayout::Grid {
                width: 8,
                empty_rows: 1,
            },
            rows: vec![ListRow {
                cell: Some(GridCell {
                    at: GridPos { column: 1, row: 1 },
                    width: 2,
                    height: 2,
                }),
                ..item("Rifle", Choice::Play, vec![])
            }],
        }],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: Some(Frame::default()),
        prompts: Vec::new(),
    });

    let frame = shell.ui_frame([1280, 720]).expect("an open menu draws");

    let colours = vertex_colours(&frame);
    let at = |role: crate::PaintRole| {
        let color = egui::Color32::from_rgba_unmultiplied(
            role.default_color()[0],
            role.default_color()[1],
            role.default_color()[2],
            role.default_color()[3],
        )
        .to_array();
        colours.iter().position(|c| *c == color)
    };
    let (well, line) = (at(crate::PaintRole::Well), at(crate::PaintRole::GridLine));
    assert!(well.is_some(), "the well is drawn");
    assert!(line.is_some(), "the gridlines are drawn");
    assert!(well < line, "the lines are over the well");
    let fill = colours
        .iter()
        .rposition(|c| *c == crate::PaintRole::CellFill.default_color());
    assert!(fill > line, "the item's fill is over the lines");
}

#[test]
fn painting_into_a_foreign_context_draws_an_overlay_without_its_icon() {
    use crate::image::ScreenImageId;
    use crate::lists::{CellIcon, GridCell, GridPos, Overlay};
    const ICON: ScreenImageId = ScreenImageId(7);
    let mut shell = shell();
    shell.add_image(
        ICON,
        &Rgba8Image::new([1, 1], vec![[255, 255, 255, 255]]).expect("one pixel"),
    );
    shell.menu_mut().push_lists(ItemLists {
        lists: vec![ItemList {
            id: ListId(1),
            header: String::new().into(),
            layout: ListLayout::Grid {
                width: 8,
                empty_rows: 1,
            },
            rows: vec![ListRow {
                cell: Some(GridCell {
                    at: GridPos { column: 0, row: 0 },
                    width: 2,
                    height: 2,
                }),
                overlay: Some(Overlay {
                    icon: Some(CellIcon {
                        image: ICON,
                        role: None,
                    }),
                    text: "Stops a bleed".to_owned(),
                }),
                ..item("Bandage", Choice::Play, vec![])
            }],
        }],
        back: None,
        bar: Vec::new(),
        input: crate::lists::InputPassing::TakeAll,
        frame: None,
        prompts: Vec::new(),
    });
    let foreign = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 720.0),
        )),
        ..egui::RawInput::default()
    };

    let mut output = foreign.run_ui(input, |ui| shell.paint(ui.ctx()));
    output.textures_delta.clear();

    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        flat_shapes(&clipped.shape, &mut shapes);
    }
    let texts: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    let icons = shapes
        .iter()
        .filter(|shape| {
            matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default())
        })
        .count();
    assert_eq!(icons, 0, "an icon's texture belongs to the shell's context");
    assert!(texts.contains(&"Bandage"), "{texts:?}");
    assert!(texts.contains(&"Stops a bleed"), "{texts:?}");
}

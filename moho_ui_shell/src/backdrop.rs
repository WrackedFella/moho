//! The look behind an open menu screen: the scene dimmed, and a panel under the rows.

use crate::lists::{CellPaint, CornerText};
use crate::menu::{BAND, Rect};
use crate::paint_role::{PaintRole, Palette};
use crate::text::ScreenText;
use crate::tooltip::TooltipPaint;

/// Space between the outermost row or text and the panel's edge, in points.
const PANEL_MARGIN: f32 = 16.0;
const PANEL_ROUNDING: f32 = 8.0;
/// Font size of a grid cell's label, in points.
const LABEL_SIZE: f32 = 14.0;
/// Font size of a grid cell's corner texts, in points.
const CORNER_SIZE: f32 = 12.0;
/// Space between a corner text and the box's edges, in points.
const CORNER_INSET: f32 = 3.0;

/// The colour of `role` as egui draws it.
fn color_of(palette: &Palette, role: PaintRole) -> egui::Color32 {
    let [r, g, b, a] = palette.color(role);
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Paints the dim over the whole window, then the panel, then `texts` and the boxes of `cells`
/// on it, then the key bar: a panel behind the boxes of `bar`, and the boxes. The panel is the
/// union of `rows` and the painted texts' rects, grown by a margin and kept on screen; no rows and
/// no texts paint no panel. The bar's panel is the union of its boxes, grown and kept the same
/// way; no bar paints no panel.
#[cfg(test)]
pub(crate) fn paint_menu(
    ctx: &egui::Context,
    palette: &Palette,
    texts: &[ScreenText],
    rows: &[Rect],
    cells: &[CellPaint],
    bar: &[CellPaint],
) {
    paint_screen(ctx, palette, texts, rows, cells, &[], bar);
}

/// [`paint_menu`] with `tooltips` painted after the cells and before the key bar: each one's
/// panel in the tooltip panel role, then its texts. They stay out of the menu panel's union.
pub(crate) fn paint_screen(
    ctx: &egui::Context,
    palette: &Palette,
    texts: &[ScreenText],
    rows: &[Rect],
    cells: &[CellPaint],
    tooltips: &[TooltipPaint],
    bar: &[CellPaint],
) {
    let painter = ctx.layer_painter(crate::text::screen_layer());
    let window = ctx.content_rect();
    painter.rect_filled(window, 0.0, color_of(palette, PaintRole::Dim));
    // The panel's size depends on the texts' laid-out rects, which exist only once painted, so
    // its slot is reserved here to keep it under them.
    let slot = painter.add(egui::Shape::Noop);
    let painted = crate::text::paint(ctx, texts);
    let bounds = rows
        .iter()
        .map(|r| egui::Rect::from_min_max(r.min.into(), r.max.into()))
        .chain(painted)
        .reduce(egui::Rect::union);
    // Clamping to the window leaves nothing to draw when everything lies off screen or the window
    // has no area.
    let panel = bounds.map(|b| b.expand(PANEL_MARGIN).intersect(window));
    if let Some(panel) = panel.filter(egui::Rect::is_positive) {
        let fill = color_of(palette, PaintRole::Panel);
        painter.set(slot, egui::Shape::rect_filled(panel, PANEL_ROUNDING, fill));
    }
    for cell in cells {
        paint_cell(&painter, cell);
    }
    for tooltip in tooltips {
        let rect = egui::Rect::from_min_max(tooltip.panel.min.into(), tooltip.panel.max.into());
        let fill = color_of(palette, PaintRole::TooltipPanel);
        painter.rect_filled(rect, PANEL_ROUNDING, fill);
        crate::text::paint(ctx, &tooltip.texts);
    }
    // The panel's top stops at the band the screens keep clear, so it never covers their content;
    // the boxes themselves always stay inside it.
    let bar_panel = bar
        .iter()
        .map(|cell| egui::Rect::from_min_max(cell.rect.min.into(), cell.rect.max.into()))
        .reduce(egui::Rect::union)
        .map(|boxes| {
            let grown = boxes.expand(PANEL_MARGIN).intersect(window);
            let top = grown.min.y.max((window.max.y - BAND).min(boxes.min.y));
            egui::Rect::from_min_max(egui::pos2(grown.min.x, top), grown.max)
        });
    if let Some(panel) = bar_panel.filter(egui::Rect::is_positive) {
        let fill = color_of(palette, PaintRole::KeyBarPanel);
        painter.rect_filled(panel, PANEL_ROUNDING, fill);
    }
    for cell in bar {
        paint_cell(&painter, cell);
    }
}

/// Strokes the box of `cell` and centres its label in it, all clipped to the cell's band. The
/// label is cut short with an ellipsis where it would not fit inside the stroke.
fn paint_cell(painter: &egui::Painter, cell: &CellPaint) {
    let clip = egui::Rect::from_min_max(cell.clip.min.into(), cell.clip.max.into());
    let painter = painter.with_clip_rect(clip);
    let rect = egui::Rect::from_min_max(cell.rect.min.into(), cell.rect.max.into());
    let [r, g, b, a] = cell.color;
    let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(cell.width, color),
        egui::StrokeKind::Inside,
    );
    if let Some(label) = &cell.label {
        let [r, g, b, a] = cell.text_color;
        let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        let mut job = egui::text::LayoutJob::simple_singleline(
            label.clone(),
            egui::FontId::proportional(LABEL_SIZE),
            color,
        );
        job.wrap =
            egui::text::TextWrapping::truncate_at_width((rect.width() - 2.0 * cell.width).max(0.0));
        let galley = painter.layout_job(job);
        let at = rect.center() - galley.size() / 2.0;
        painter.galley(at, galley, color);
    }
    paint_corners(&painter, rect, cell);
}

/// Draws each of `cell`'s corner texts in its corner of `rect`, inset by `CORNER_INSET`. A text
/// is cut short with an ellipsis to the box's inner width, or to half of it when the other
/// corner on the same edge has text too.
fn paint_corners(painter: &egui::Painter, rect: egui::Rect, cell: &CellPaint) {
    let corners = &cell.corners;
    let inner = (rect.width() - 2.0 * CORNER_INSET).max(0.0);
    let share = |other: &Option<CornerText>| {
        if other.as_ref().is_some_and(|other| !other.text.is_empty()) {
            inner / 2.0
        } else {
            inner
        }
    };
    let placed = [
        (&corners.top_left, share(&corners.top_right), false, false),
        (&corners.top_right, share(&corners.top_left), true, false),
        (
            &corners.bottom_left,
            share(&corners.bottom_right),
            false,
            true,
        ),
        (
            &corners.bottom_right,
            share(&corners.bottom_left),
            true,
            true,
        ),
    ];
    for (corner, width, right, bottom) in placed {
        let Some(CornerText { text, color }) = corner else {
            continue;
        };
        let [red, green, blue, alpha] = *color;
        let color = egui::Color32::from_rgba_unmultiplied(red, green, blue, alpha);
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.clone(),
            egui::FontId::proportional(CORNER_SIZE),
            color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        let galley = painter.layout_job(job);
        let left = if right {
            rect.max.x - CORNER_INSET - galley.size().x
        } else {
            rect.min.x + CORNER_INSET
        };
        let top = if bottom {
            rect.max.y - CORNER_INSET - galley.size().y
        } else {
            rect.min.y + CORNER_INSET
        };
        painter.galley(egui::pos2(left, top), galley, color);
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::lists::{CornerText, Corners};
    use crate::menu::{MenuItem, MenuScreen, MenuStack};
    use crate::settings::{EngineSetting, EngineSettings};
    use crate::text::Anchor;

    /// Every role a text is drawn in.
    const TEXT_ROLES: [PaintRole; 8] = [
        PaintRole::Text,
        PaintRole::TextFocused,
        PaintRole::TextWarning,
        PaintRole::Cell,
        PaintRole::CellFocused,
        PaintRole::KeyBarEntry,
        PaintRole::KeyBarEntryGreyed,
        PaintRole::SlotEmptyText,
    ];

    /// The default colour of `role` as egui holds it.
    fn default_fill(role: PaintRole) -> egui::Color32 {
        color_of(&Palette::default(), role)
    }

    fn screen(width: f32, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))
    }

    fn flatten<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flatten(s, out)),
            egui::Shape::Noop => {}
            other => out.push(other),
        }
    }

    /// Paints with `paint` on a window of the given size in points and returns the shapes in
    /// paint order, with groups flattened and no-ops dropped.
    fn shapes_of(
        size: egui::Rect,
        mut paint: impl FnMut(&egui::Context),
    ) -> (Vec<egui::Shape>, egui::Rect) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(size),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| paint(ui.ctx()));
        output.textures_delta.clear();
        let mut flat = Vec::new();
        for clipped in &output.shapes {
            flatten(&clipped.shape, &mut flat);
        }
        (flat.into_iter().cloned().collect(), size)
    }

    fn filled(shape: &egui::Shape) -> Option<(egui::Rect, egui::Color32)> {
        match shape {
            egui::Shape::Rect(rect) => Some((rect.rect, rect.fill)),
            _ => None,
        }
    }

    fn text_string(shape: &egui::Shape) -> Option<&str> {
        match shape {
            egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        }
    }

    fn label(text: &str, offset: [f32; 2]) -> ScreenText {
        ScreenText {
            text: text.to_owned(),
            anchor: Anchor::Center,
            offset,
            size: 36.0,
            color: PaintRole::Text.default_color(),
            clip: None,
        }
    }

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
        let (panel_rect, panel_fill) =
            filled(&shapes[1]).expect("the panel is a filled rect second");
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

    const WHITE: f32 = 1.0;
    const BLACK: f32 = 0.0;
    /// The main pass clears to black.
    const CLEAR: f32 = 0.0;

    fn to_linear(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(linear: [f32; 3]) -> f32 {
        0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
    }

    /// The contrast of an opaque text colour over a grey scene (sRGB value `grey`) under the dim
    /// and the panel, with the layers blended in linear space or in gamma space.
    fn contrast(text: [u8; 4], grey: f32, linear_blend: bool) -> f32 {
        let space = |c: f32| if linear_blend { to_linear(c) } else { c };
        let mut shown = [space(grey); 3];
        for layer in [PaintRole::Dim, PaintRole::Panel] {
            let [r, g, b, a] = default_fill(layer).to_srgba_unmultiplied();
            let alpha = f32::from(a) / 255.0;
            for (acc, c) in shown.iter_mut().zip([r, g, b]) {
                *acc = space(f32::from(c) / 255.0) * alpha + *acc * (1.0 - alpha);
            }
        }
        let background = luminance(shown.map(|c| if linear_blend { c } else { to_linear(c) }));
        let [r, g, b, _] = text;
        let foreground = luminance([r, g, b].map(|c| to_linear(f32::from(c) / 255.0)));
        let (hi, lo) = if foreground > background {
            (foreground, background)
        } else {
            (background, foreground)
        };
        (hi + 0.05) / (lo + 0.05)
    }

    fn assert_readable(grey: f32) -> Result<(), TestCaseError> {
        for role in TEXT_ROLES {
            for linear_blend in [true, false] {
                let ratio = contrast(role.default_color(), grey, linear_blend);
                prop_assert!(
                    ratio >= 4.5,
                    "{role:?} over grey {grey} (linear blend {linear_blend}) is {ratio}:1"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn every_menu_text_colour_has_at_least_4_5_to_1_over_any_background() {
        for grey in [WHITE, BLACK, CLEAR] {
            assert_readable(grey).expect("a pure white, black or clear scene stays readable");
        }
    }

    proptest! {
        #[test]
        fn every_menu_text_colour_is_readable_over_any_grey(grey in 0.0f32..=1.0) {
            assert_readable(grey)?;
        }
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

    fn row(min: [f32; 2], max: [f32; 2]) -> Rect {
        Rect { min, max }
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
                stack.scroll(1000.0);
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
                        stack.scroll(1000.0);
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

    fn color32(color: [u8; 4]) -> egui::Color32 {
        egui::Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3])
    }

    fn egui_rect(rect: Rect) -> egui::Rect {
        egui::Rect::from_min_max(rect.min.into(), rect.max.into())
    }

    fn cell(rect: Rect, clip: Rect, color: [u8; 4], width: f32, label: Option<&str>) -> CellPaint {
        CellPaint {
            rect,
            clip,
            color,
            text_color: color,
            width,
            label: label.map(str::to_owned),
            corners: Corners::default(),
        }
    }

    /// The shapes in paint order, each with the clip rectangle it is painted under.
    fn clipped_shapes_of(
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

    /// A rect shape with no fill that has a stroke: its rect, stroke colour and stroke width.
    fn stroked(shape: &egui::Shape) -> Option<(egui::Rect, egui::Color32, f32)> {
        match shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::TRANSPARENT => {
                Some((rect.rect, rect.stroke.color, rect.stroke.width))
            }
            _ => None,
        }
    }

    fn galley_of(shape: &egui::Shape) -> Option<&egui::epaint::Galley> {
        match shape {
            egui::Shape::Text(text) => Some(&text.galley),
            _ => None,
        }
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

    const YELLOW: [u8; 4] = [255, 220, 0, 255];
    const PALE: [u8; 4] = [255, 255, 255, 255];
    const ORANGE: [u8; 4] = [255, 140, 0, 255];

    fn corner(text: &str, color: [u8; 4]) -> Option<CornerText> {
        Some(CornerText {
            text: text.to_owned(),
            color,
        })
    }

    fn cell_with_corners(rect: Rect, clip: Rect, corners: Corners) -> CellPaint {
        CellPaint {
            corners,
            ..cell(rect, clip, PaintRole::Text.default_color(), 1.0, None)
        }
    }

    /// The painted text `wanted`: its bounds, its colour and its font size.
    fn painted(shapes: &[egui::Shape], wanted: &str) -> (egui::Rect, egui::Color32, f32) {
        let shape = shapes
            .iter()
            .find(|shape| text_string(shape) == Some(wanted))
            .unwrap_or_else(|| panic!("{wanted:?} is not painted: {shapes:?}"));
        let format = &galley_of(shape).expect("a text").job.sections[0].format;
        (
            shape.visual_bounding_rect(),
            format.color,
            format.font_id.size,
        )
    }

    #[test]
    fn each_corner_text_draws_in_its_corner_in_the_games_colour() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let rect = row([100.0, 100.0], [196.0, 196.0]);
        let centre = egui_rect(rect).center();
        // (text, colour, in the right half, in the bottom half, the corners to draw it with)
        let examples: [(&str, [u8; 4], bool, bool, Corners); 4] = [
            (
                "85%",
                YELLOW,
                true,
                false,
                Corners {
                    top_right: corner("85%", YELLOW),
                    ..Corners::default()
                },
            ),
            (
                "3",
                PALE,
                true,
                true,
                Corners {
                    bottom_right: corner("3", PALE),
                    ..Corners::default()
                },
            ),
            (
                "17/30",
                ORANGE,
                false,
                true,
                Corners {
                    bottom_left: corner("17/30", ORANGE),
                    ..Corners::default()
                },
            ),
            (
                "A",
                PALE,
                false,
                false,
                Corners {
                    top_left: corner("A", PALE),
                    ..Corners::default()
                },
            ),
        ];

        for (text, color, right, bottom, corners) in examples {
            let (shapes, _) = shapes_of(window, |ctx| {
                paint_menu(
                    ctx,
                    &Palette::default(),
                    &[],
                    &[],
                    &[cell_with_corners(rect, band, corners.clone())],
                    &[],
                );
            });

            let (bounds, painted_color, size) = painted(&shapes, text);

            assert_eq!(painted_color, color32(color), "{text}: the game's colour");
            assert_eq!(size, 12.0, "{text}: corner texts are 12 points");
            assert!(egui_rect(rect).contains_rect(bounds), "{text}: {bounds:?}");
            assert_eq!(bounds.center().x > centre.x, right, "{text}: {bounds:?}");
            assert_eq!(bounds.center().y > centre.y, bottom, "{text}: {bounds:?}");
        }
    }

    #[test]
    fn a_stack_cell_draws_two_corner_texts_without_overlap() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let rect = row([100.0, 100.0], [136.0, 136.0]);
        let stack = cell_with_corners(
            rect,
            band,
            Corners {
                top_right: corner("94%", YELLOW),
                bottom_right: corner("x14", PALE),
                ..Corners::default()
            },
        );

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&stack),
                &[],
            );
        });

        let (count, count_color, _) = painted(&shapes, "x14");
        let (condition, condition_color, _) = painted(&shapes, "94%");
        assert_eq!(count_color, color32(PALE));
        assert_eq!(condition_color, color32(YELLOW));
        assert!(
            count.center().y > condition.center().y,
            "{count:?} {condition:?}"
        );
        assert!(
            !count.intersects(condition),
            "{count:?} overlaps {condition:?}"
        );
        for bounds in [count, condition] {
            assert!(egui_rect(rect).contains_rect(bounds), "{bounds:?}");
            assert!(bounds.center().x > egui_rect(rect).center().x, "{bounds:?}");
        }
    }

    #[test]
    fn a_label_is_drawn_in_the_text_colour_and_the_stroke_in_the_box_colour() {
        let window = screen(1280.0, 720.0);
        let stroke = [200, 40, 40, 255];
        let label = [40, 200, 40, 255];
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let slot = CellPaint {
            text_color: label,
            ..cell(
                row([100.0, 100.0], [196.0, 196.0]),
                band,
                stroke,
                1.0,
                Some("Empty"),
            )
        };

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&slot),
                &[],
            );
        });

        let strokes: Vec<_> = shapes.iter().filter_map(stroked).map(|s| s.1).collect();
        assert_eq!(strokes, [color32(stroke)], "the box");
        assert_eq!(painted(&shapes, "Empty").1, color32(label), "the label");
    }

    #[test]
    fn a_cell_without_corners_draws_no_corner_text() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let with = CellPaint {
            corners: Corners {
                bottom_right: corner("x2", PALE),
                ..Corners::default()
            },
            ..cell(
                row([100.0, 100.0], [196.0, 196.0]),
                band,
                PaintRole::Text.default_color(),
                1.0,
                Some("Ok"),
            )
        };
        let without = cell(
            row([200.0, 100.0], [296.0, 196.0]),
            band,
            PaintRole::Text.default_color(),
            1.0,
            Some("Ok"),
        );

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                &[with.clone(), without.clone()],
                &[],
            );
        });

        painted(&shapes, "x2");
        let in_without: Vec<_> = shapes
            .iter()
            .filter(|shape| galley_of(shape).is_some())
            .filter(|shape| egui_rect(without.rect).intersects(shape.visual_bounding_rect()))
            .collect();
        assert_eq!(in_without.len(), 1, "only the label: {in_without:?}");
    }

    #[test]
    fn a_long_corner_text_is_truncated_to_its_share_of_the_edge() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let rect = row([100.0, 100.0], [196.0, 196.0]);
        let long = "12345678901234567890";
        let alone = cell_with_corners(
            rect,
            band,
            Corners {
                bottom_left: corner(long, PALE),
                ..Corners::default()
            },
        );
        let shared = cell_with_corners(
            rect,
            band,
            Corners {
                bottom_left: corner(long, PALE),
                bottom_right: corner(long, PALE),
                ..Corners::default()
            },
        );

        let (alone_shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&alone),
                &[],
            );
        });
        let (shared_shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&shared),
                &[],
            );
        });

        let alone_galleys: Vec<_> = alone_shapes.iter().filter_map(galley_of).collect();
        assert_eq!(alone_galleys.len(), 1, "{alone_shapes:?}");
        assert!(alone_galleys[0].elided, "cut short with an ellipsis");
        assert!(
            alone_galleys[0].size().x <= 94.0,
            "{}",
            alone_galleys[0].size().x
        );
        assert!(
            alone_galleys[0].size().x > 47.0,
            "alone it gets the whole edge"
        );
        let shared_shapes: Vec<_> = shared_shapes
            .iter()
            .filter(|shape| galley_of(shape).is_some())
            .collect();
        assert_eq!(shared_shapes.len(), 2, "{shared_shapes:?}");
        for shape in &shared_shapes {
            let galley = galley_of(shape).expect("a text");
            assert!(galley.elided);
            assert!(galley.size().x <= 47.0, "{}", galley.size().x);
        }
        assert!(
            !shared_shapes[0]
                .visual_bounding_rect()
                .intersects(shared_shapes[1].visual_bounding_rect()),
            "the two halves of the edge do not overlap"
        );
    }

    #[test]
    fn an_empty_corner_text_does_not_halve_the_other_corner_on_its_edge() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let tiny = cell_with_corners(
            row([100.0, 100.0], [136.0, 136.0]),
            band,
            Corners {
                bottom_left: corner("", PALE),
                bottom_right: corner("12345678901234567890", PALE),
                ..Corners::default()
            },
        );

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&tiny),
                &[],
            );
        });

        let long = shapes
            .iter()
            .filter_map(galley_of)
            .find(|galley| galley.job.text.starts_with('1'))
            .expect("the long text is painted");
        assert!(long.elided);
        assert!(long.size().x <= 34.0, "{}", long.size().x);
        assert!(
            long.size().x > 17.0,
            "an empty text takes no share of the edge"
        );
    }

    #[test]
    fn two_top_corner_texts_on_a_small_cell_share_the_top_edge_without_overlap() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let rect = row([100.0, 100.0], [136.0, 136.0]);
        let both = cell_with_corners(
            rect,
            band,
            Corners {
                top_left: corner("A", PALE),
                top_right: corner("85%", YELLOW),
                ..Corners::default()
            },
        );
        let left_only = cell_with_corners(
            rect,
            band,
            Corners {
                top_left: corner("12345678901234567890", PALE),
                ..Corners::default()
            },
        );

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&both),
                &[],
            );
        });
        let (alone_shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&left_only),
                &[],
            );
        });

        let letter = shapes
            .iter()
            .find(|shape| text_string(shape) == Some("A"))
            .expect("A is painted")
            .visual_bounding_rect();
        let percent = shapes
            .iter()
            .filter(|shape| galley_of(shape).is_some_and(|galley| galley.job.text.starts_with('8')))
            .map(egui::Shape::visual_bounding_rect)
            .next()
            .expect("the percentage is painted");
        assert!(
            !letter.intersects(percent),
            "{letter:?} overlaps {percent:?}"
        );
        for bounds in [letter, percent] {
            assert!(egui_rect(rect).contains_rect(bounds), "{bounds:?}");
            assert!(bounds.center().y < egui_rect(rect).center().y, "{bounds:?}");
        }
        assert!(letter.center().x < percent.center().x);
        let alone = alone_shapes
            .iter()
            .find_map(galley_of)
            .expect("the long text is painted");
        assert!(alone.elided);
        assert!(alone.size().x <= 34.0, "{}", alone.size().x);
        assert!(alone.size().x > 17.0, "alone it gets the whole edge");
    }

    fn long_strings() -> Vec<String> {
        let mut strings: Vec<String> = (1..=12).map(|n| "W".repeat(n)).collect();
        strings.extend((1..=20).map(|n| "1234567890".repeat(2)[..n].to_owned()));
        strings.extend((1..=20).map(|n| "iW".repeat(10)[..n].to_owned()));
        strings
    }

    fn painted_bounds(window: egui::Rect, cell: &CellPaint) -> Vec<egui::Rect> {
        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(cell),
                &[],
            );
        });
        shapes
            .iter()
            .filter(|shape| galley_of(shape).is_some())
            .map(egui::Shape::visual_bounding_rect)
            .collect()
    }

    #[test]
    fn a_lone_long_corner_text_stays_inside_the_box() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        for size in [96.0, 36.0] {
            let rect = row([100.0, 100.0], [100.0 + size, 100.0 + size]);
            for text in long_strings() {
                for right in [false, true] {
                    let only = corner(&text, PALE);
                    let corners = if right {
                        Corners {
                            bottom_right: only,
                            ..Corners::default()
                        }
                    } else {
                        Corners {
                            bottom_left: only,
                            ..Corners::default()
                        }
                    };
                    let boxed = cell_with_corners(rect, band, corners);

                    let bounds = painted_bounds(window, &boxed);

                    assert_eq!(bounds.len(), 1, "{text:?}");
                    assert!(
                        egui_rect(rect).contains_rect(bounds[0]),
                        "{size}pt {text:?} right={right}: {:?} outside {rect:?}",
                        bounds[0]
                    );
                }
            }
        }
    }

    #[test]
    fn two_long_corner_texts_on_one_edge_of_a_small_cell_do_not_overlap() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let rect = row([100.0, 100.0], [136.0, 136.0]);
        for text in long_strings() {
            let boxed = cell_with_corners(
                rect,
                band,
                Corners {
                    bottom_left: corner(&text, PALE),
                    bottom_right: corner(&text, YELLOW),
                    ..Corners::default()
                },
            );

            let bounds = painted_bounds(window, &boxed);

            assert_eq!(bounds.len(), 2, "{text:?}");
            assert!(
                !bounds[0].intersects(bounds[1]),
                "{text:?}: {:?} overlaps {:?}",
                bounds[0],
                bounds[1]
            );
            for bound in bounds {
                assert!(
                    egui_rect(rect).contains_rect(bound),
                    "{text:?}: {bound:?} outside the box"
                );
            }
        }
    }

    #[test]
    fn a_corner_colour_with_alpha_is_painted_straight_alpha() {
        let window = screen(1280.0, 720.0);
        let band = row([60.0, 56.0], [460.0, 664.0]);
        let faint = cell_with_corners(
            row([100.0, 100.0], [196.0, 196.0]),
            band,
            Corners {
                top_left: corner("A", [200, 100, 50, 128]),
                ..Corners::default()
            },
        );

        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                std::slice::from_ref(&faint),
                &[],
            );
        });

        let (_, color, _) = painted(&shapes, "A");
        assert_eq!(
            color,
            egui::Color32::from_rgba_unmultiplied(200, 100, 50, 128)
        );
    }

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

    const BAR_FILL: [u8; 4] = [1, 2, 3, 255];

    fn bar_stack(count: usize) -> MenuStack<()> {
        let mut stack = MenuStack::new();
        stack.push(MenuScreen {
            bar: (0..count)
                .map(|at| crate::key_bar::KeyBarEntry {
                    label: format!("E{at}"),
                    bindings: vec![],
                    greyed: false,
                    action: (),
                })
                .collect(),
            ..MenuScreen::default()
        });
        stack
    }

    fn bar_palette() -> Palette {
        let mut palette = Palette::default();
        palette.set(PaintRole::KeyBarPanel, BAR_FILL);
        palette
    }

    fn fills_of(shapes: &[egui::Shape], color: [u8; 4]) -> Vec<(usize, egui::Rect)> {
        shapes
            .iter()
            .enumerate()
            .filter_map(|(at, shape)| {
                filled(shape)
                    .filter(|(_, fill)| *fill == color32(color))
                    .map(|(rect, _)| (at, rect))
            })
            .collect()
    }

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
            .position(|shape| {
                stroked(shape).is_some_and(|(rect, ..)| rect == egui_rect(bar[0].rect))
            })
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
}

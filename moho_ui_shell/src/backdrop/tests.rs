use super::*;
use crate::lists::Corners;
use crate::menu::{MenuScreen, MenuStack};
use crate::text::Anchor;

mod bar;
mod cells;
mod contrast;
mod corners;
mod frame;
mod greyed;
mod headers;
mod marks;
mod overlay;
mod panel;
mod roles;
mod tooltips;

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

fn row(min: [f32; 2], max: [f32; 2]) -> Rect {
    Rect { min, max }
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
        overlay: None,
    }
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

const BAR_FILL: [u8; 4] = [1, 2, 3, 255];

fn bar_stack(count: usize) -> MenuStack<()> {
    let mut stack = MenuStack::new();
    stack.push(MenuScreen {
        bar: (0..count)
            .map(|at| crate::key_bar::KeyBarEntry {
                label: format!("E{at}"),
                bindings: vec![],
                greyed: false,
                hidden: false,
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

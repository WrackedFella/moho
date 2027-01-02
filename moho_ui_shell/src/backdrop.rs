//! The look behind an open menu screen: the scene dimmed, and a panel under the rows.

use crate::image::ScreenImages;
use crate::lists::overlay;
use crate::lists::{CellPaint, CornerText, FillPaint, HeaderPaint, Overlay};
use crate::menu::{BAND, Rect};
use crate::paint_role::{PaintRole, Palette};
use crate::text::ScreenText;
use crate::tooltip::{BarPaint, Fill, TooltipPaint};

/// Space between the outermost row or text and the panel's edge, in points.
const PANEL_MARGIN: f32 = 16.0;
pub(crate) const PANEL_ROUNDING: f32 = 8.0;
/// Font size of a grid cell's label, in points.
const LABEL_SIZE: f32 = 14.0;
/// Font size of a grid cell's corner texts, in points.
pub(crate) const CORNER_SIZE: f32 = 12.0;
/// Space between a corner text and the box's edges, in points.
const CORNER_INSET: f32 = 3.0;

/// The colour of `role` as egui draws it.
pub(crate) fn color_of(palette: &Palette, role: PaintRole) -> egui::Color32 {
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
#[cfg(test)]
pub(crate) fn paint_screen(
    ctx: &egui::Context,
    palette: &Palette,
    texts: &[ScreenText],
    rows: &[Rect],
    cells: &[CellPaint],
    tooltips: &[TooltipPaint],
    bar: &[CellPaint],
) {
    let layers = Layers {
        texts,
        rows,
        selection: None,
        backing: None,
        headers: &[],
        cells,
        greyed: &[],
        marks: &[],
        tooltips,
        bar,
    };
    paint_layers(ctx, palette, &layers);
}

/// What a menu screen paints, back to front: the `selection` fill goes after the panel and before
/// the cells and texts' boxes. `backing`, when `Some`, is painted in order in the panel's place.
/// The `headers` follow the backing: their texts, cut with an ellipsis at their widest width, then
/// their bars.
pub(crate) struct Layers<'a> {
    pub texts: &'a [ScreenText],
    pub rows: &'a [Rect],
    pub selection: Option<&'a FillPaint>,
    pub backing: Option<&'a [Fill]>,
    pub headers: &'a [HeaderPaint],
    pub cells: &'a [CellPaint],
    /// The fills over the items that do not fit, painted after the cells and under the tooltips.
    pub greyed: &'a [FillPaint],
    /// The dots of the changed rows, painted in `PaintRole::SettingChanged` over the panel's
    /// margin; they never grow the panel.
    pub marks: &'a [Rect],
    pub tooltips: &'a [TooltipPaint],
    pub bar: &'a [CellPaint],
}

/// Paints `layers` as [`paint_screen`] does, with the selection fill over the panel, drawing no
/// icons.
#[cfg(test)]
pub(crate) fn paint_layers(ctx: &egui::Context, palette: &Palette, layers: &Layers<'_>) {
    paint_layers_with_images(ctx, palette, layers, &ScreenImages::default());
}

/// [`paint_layers`] with the cells' overlay icons looked up in `images`.
pub(crate) fn paint_layers_with_images(
    ctx: &egui::Context,
    palette: &Palette,
    layers: &Layers<'_>,
    images: &ScreenImages,
) {
    let Layers {
        texts,
        rows,
        selection,
        backing,
        headers,
        cells,
        greyed,
        marks,
        tooltips,
        bar,
    } = *layers;
    let painter = ctx.layer_painter(crate::text::screen_layer());
    let window = ctx.content_rect();
    painter.rect_filled(window, 0.0, color_of(palette, PaintRole::Dim));
    // The panel's size depends on the texts' laid-out rects, which exist only once painted, so
    // its slot is reserved here to keep it under them; the selection fill's follows it, so the
    // fill sits on the panel and under the texts.
    let slot = painter.add(egui::Shape::Noop);
    let selection_slot = painter.add(egui::Shape::Noop);
    let mut painted = crate::text::paint(ctx, texts);
    let header_texts: Vec<_> = headers
        .iter()
        .flat_map(|header| &header.texts)
        .map(|shown| (&shown.text, shown.cut.then_some(shown.widest)))
        .collect();
    painted.extend(crate::text::paint_cut(ctx, &header_texts));
    for bar in headers.iter().flat_map(|header| &header.bars) {
        paint_bar(&painter, bar);
        painted.extend(
            bar.fills()
                .map(|flat| egui::Rect::from_min_max(flat.rect.min.into(), flat.rect.max.into())),
        );
    }
    if let Some(backing) = backing {
        let fills = backing
            .iter()
            .map(|fill| {
                let rect = egui::Rect::from_min_max(fill.rect.min.into(), fill.rect.max.into());
                let [r, g, b, a] = fill.color;
                let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
                egui::Shape::rect_filled(rect, 0.0, color)
            })
            .collect();
        painter.set(slot, egui::Shape::Vec(fills));
    } else {
        let bounds = rows
            .iter()
            .map(|r| egui::Rect::from_min_max(r.min.into(), r.max.into()))
            .chain(painted)
            .reduce(egui::Rect::union);
        // Clamping to the window leaves nothing to draw when everything lies off screen or the
        // window has no area.
        let panel = bounds.map(|b| b.expand(PANEL_MARGIN).intersect(window));
        if let Some(panel) = panel.filter(egui::Rect::is_positive) {
            let fill = color_of(palette, PaintRole::Panel);
            painter.set(slot, egui::Shape::rect_filled(panel, PANEL_ROUNDING, fill));
        }
    }
    if let Some(selection) = selection {
        let clip = egui::Rect::from_min_max(selection.clip.min.into(), selection.clip.max.into());
        let rect = egui::Rect::from_min_max(selection.rect.min.into(), selection.rect.max.into());
        let fill =
            egui::epaint::RectShape::filled(rect, 0.0, color_of(palette, PaintRole::Selection));
        painter
            .with_clip_rect(clip)
            .set(selection_slot, egui::Shape::Rect(fill));
    }
    for cell in cells {
        paint_cell(&painter, palette, images, cell);
    }
    paint_greyed(&painter, palette, greyed);
    paint_marks(&painter, palette, marks);
    for tooltip in tooltips {
        let fill = color_of(palette, tooltip.role);
        let rect = egui::Rect::from_min_max(tooltip.panel.min.into(), tooltip.panel.max.into());
        painter.rect_filled(rect, PANEL_ROUNDING, fill);
        for bar in &tooltip.bars {
            paint_bar(&painter, bar);
        }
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
        paint_cell(&painter, palette, images, cell);
    }
}

/// Covers each of `greyed` with the see-through fill, cut to its clip.
fn paint_greyed(painter: &egui::Painter, palette: &Palette, greyed: &[FillPaint]) {
    for fill in greyed {
        let clip = egui::Rect::from_min_max(fill.clip.min.into(), fill.clip.max.into());
        let rect = egui::Rect::from_min_max(fill.rect.min.into(), fill.rect.max.into());
        painter.with_clip_rect(clip).rect_filled(
            rect,
            0.0,
            color_of(palette, PaintRole::ItemGreyed),
        );
    }
}

/// Paints a dot in each of `marks`. They sit in the panel's margin and are painted after the
/// panel is sized, so they never grow it.
fn paint_marks(painter: &egui::Painter, palette: &Palette, marks: &[Rect]) {
    for mark in marks {
        let rect = egui::Rect::from_min_max(mark.min.into(), mark.max.into());
        painter.circle_filled(
            rect.center(),
            rect.width().min(rect.height()) / 2.0,
            color_of(palette, PaintRole::SettingChanged),
        );
    }
}

/// Fills a bar's rects in order: track, fill, spans, then marks.
fn paint_bar(painter: &egui::Painter, bar: &BarPaint) {
    for flat in bar.fills() {
        let rect = egui::Rect::from_min_max(flat.rect.min.into(), flat.rect.max.into());
        let [r, g, b, a] = flat.color;
        painter.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(r, g, b, a));
    }
}

/// Strokes the box of `cell` and centres its label in it, all clipped to the cell's band. The
/// label is cut short with an ellipsis where it would not fit inside the stroke.
///
/// A cell with an overlay has its see-through fill under the stroke, and the overlay's name, icon
/// and words over it in place of the label and the corner texts.
fn paint_cell(painter: &egui::Painter, palette: &Palette, images: &ScreenImages, cell: &CellPaint) {
    let clip = egui::Rect::from_min_max(cell.clip.min.into(), cell.clip.max.into());
    let painter = painter.with_clip_rect(clip);
    let rect = egui::Rect::from_min_max(cell.rect.min.into(), cell.rect.max.into());
    let [r, g, b, a] = cell.color;
    let color = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    if cell.overlay.is_some() {
        painter.rect_filled(rect, 0.0, color_of(palette, PaintRole::CellOverlay));
    }
    painter.rect_stroke(
        rect,
        0.0,
        egui::Stroke::new(cell.width, color),
        egui::StrokeKind::Inside,
    );
    if let Some(overlay) = &cell.overlay {
        paint_overlay(&painter, palette, images, cell, overlay);
        return;
    }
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

/// Draws `overlay`'s name, then its icon, then its words, laid out in `cell`'s box. An icon whose
/// image was never added is left out.
fn paint_overlay(
    painter: &egui::Painter,
    palette: &Palette,
    images: &ScreenImages,
    cell: &CellPaint,
    overlay: &Overlay,
) {
    let color = color_of(palette, PaintRole::CellOverlayText);
    let galley = |text: &str, size: f32| {
        painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(size), color)
    };
    let measure = |text: &str, size: f32| galley(text, size).size().x;
    let name = cell.label.as_deref().unwrap_or_default();
    // An icon with no texture takes no room, so the words centre as they do with no icon.
    let icon = overlay
        .icon
        .and_then(|shown| images.texture(shown.image).map(|texture| (shown, texture)));
    let iconless;
    let to_lay = if icon.is_none() && overlay.icon.is_some() {
        iconless = Overlay {
            icon: None,
            text: overlay.text.clone(),
        };
        &iconless
    } else {
        overlay
    };
    let laid = overlay::layout(cell.rect, name, to_lay, &measure);
    let line = |line: &overlay::Line, size: f32| {
        if line.text.is_empty() {
            return;
        }
        let galley = galley(&line.text, size);
        let rect = egui::Rect::from_min_max(line.rect.min.into(), line.rect.max.into());
        painter.galley(rect.center() - galley.size() / 2.0, galley, color);
    };
    line(&laid.name, overlay::NAME_SIZE);
    if let (Some(rect), Some((shown, texture))) = (laid.icon, icon) {
        let tint = shown
            .role
            .map_or(egui::Color32::WHITE, |role| color_of(palette, role));
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let rect = egui::Rect::from_min_max(rect.min.into(), rect.max.into());
        painter.image(texture, rect, uv, tint);
    }
    for words in &laid.words {
        line(words, overlay::WORDS_SIZE);
    }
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
mod tests;

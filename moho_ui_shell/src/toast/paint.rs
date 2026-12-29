//! The layout and drawing of the toasts.

use super::Toasts;
use crate::backdrop::{PANEL_ROUNDING, color_of};
use crate::paint_role::{PaintRole, Palette};
use crate::text::{align, screen_layer};

/// Font size of a toast's line, in points.
const TEXT_SIZE: f32 = 18.0;
/// Space between a toast's text and the strip's sides, and above and below, in points.
const PAD: egui::Vec2 = egui::vec2(16.0, 8.0);
/// Space between two strips, in points.
const GAP: f32 = 8.0;
/// The stack's distance from the window's edges, in points.
const INSET: f32 = 16.0;
/// How far a full pulse moves the strip's colour towards its text's.
const PULSE_SHARE: f32 = 0.3;

/// `from` moved `share` of the way to `to`, in straight alpha.
fn blend(from: egui::Color32, to: egui::Color32, share: f32) -> egui::Color32 {
    let [fr, fg, fb, fa] = from.to_srgba_unmultiplied().map(f32::from);
    let [tr, tg, tb, ta] = to.to_srgba_unmultiplied().map(f32::from);
    let mix = |a: f32, b: f32| (a + (b - a) * share).round().clamp(0.0, 255.0) as u8;
    egui::Color32::from_rgba_unmultiplied(mix(fr, tr), mix(fg, tg), mix(fb, tb), mix(fa, ta))
}

/// Paints the toasts on the screen layer, over the menu and under the console.
pub(crate) fn paint(ctx: &egui::Context, palette: &Palette, toasts: &Toasts) {
    let shown: Vec<_> = toasts.visible().collect();
    if shown.is_empty() {
        return;
    }
    let painter = ctx.layer_painter(screen_layer());
    let screen = ctx.content_rect();
    let inside = screen.shrink(INSET);
    let ink = color_of(palette, PaintRole::ToastText);
    let backing = color_of(palette, PaintRole::ToastStrip);
    let widest_text = (inside.width() - 2.0 * PAD.x).max(0.0);

    let lines: Vec<_> = shown
        .iter()
        .map(|toast| {
            let colour = if toast.opacity < 1.0 {
                ink.gamma_multiply(toast.opacity)
            } else {
                ink
            };
            let mut job = egui::text::LayoutJob::simple_singleline(
                toast.text.to_owned(),
                egui::FontId::proportional(TEXT_SIZE),
                colour,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width(widest_text);
            painter.layout_job(job)
        })
        .collect();
    let sizes: Vec<egui::Vec2> = lines.iter().map(|line| line.size() + 2.0 * PAD).collect();
    let width = sizes.iter().map(|size| size.x).fold(0.0, f32::max);
    let height = sizes.iter().map(|size| size.y).sum::<f32>() + GAP * (sizes.len() - 1) as f32;

    let (anchor, offset) = toasts.place();
    let align = align(anchor);
    let from = align.pos_in_rect(&screen) + egui::vec2(f32::from(offset[0]), f32::from(offset[1]));
    let mut stack = align.anchor_size(from, egui::vec2(width, height));
    stack = stack.translate(egui::vec2(
        shift(stack.min.x, stack.max.x, inside.min.x, inside.max.x),
        shift(stack.min.y, stack.max.y, inside.min.y, inside.max.y),
    ));

    let mut top = stack.min.y;
    for ((toast, line), size) in shown.iter().zip(lines).zip(sizes) {
        let left = match align.x() {
            egui::Align::Min => stack.min.x,
            egui::Align::Center => stack.center().x - size.x / 2.0,
            egui::Align::Max => stack.max.x - size.x,
        };
        let strip = egui::Rect::from_min_size(egui::pos2(left, top), size);
        let mut fill = if toast.pulse > 0.0 {
            blend(backing, ink, PULSE_SHARE * toast.pulse)
        } else {
            backing
        };
        if toast.opacity < 1.0 {
            fill = fill.gamma_multiply(toast.opacity);
        }
        painter.rect_filled(strip, PANEL_ROUNDING, fill);
        painter.galley(strip.min + PAD, line, ink);
        top += size.y + GAP;
    }
}

/// How far to move a span `min..max` so it lies within `low..high`; it keeps `min` when it is
/// too long to fit.
fn shift(min: f32, max: f32, low: f32, high: f32) -> f32 {
    if min < low {
        low - min
    } else if max > high {
        (high - max).max(low - min)
    } else {
        0.0
    }
}

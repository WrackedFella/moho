//! Game-drawn screen text: immediate-mode text a game queues each frame and the shell paints.

/// The point of the screen a text is positioned from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

impl Anchor {
    /// The offset that puts this anchor's point of an element at `point` (logical points from
    /// the top left) on a `screen` that size: free placement with this anchor as the pivot.
    ///
    /// Shapes are placed exactly. Images and text anchor to egui's content rectangle, which
    /// egui rounds to its pixel grid, so on a fractional window size they land up to a few
    /// hundredths of a point from the same point.
    pub fn offset_to(self, point: [f32; 2], screen: [f32; 2]) -> [f32; 2] {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::from(screen));
        let anchor_point = align(self).pos_in_rect(&rect);
        [point[0] - anchor_point.x, point[1] - anchor_point.y]
    }
}

/// One line of text drawn over the game for a single frame.
///
/// `offset` is in logical points on screen axes (x right, y down) from the anchor point; `color`
/// is straight-alpha sRGBA.
///
/// Use a few fixed `size`s: egui rasterises each new size into its font atlas, so varying sizes
/// grow the texture and cost upload deltas. A `size` that is not finite and positive draws nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenText {
    pub text: String,
    pub anchor: Anchor,
    pub offset: [f32; 2],
    pub size: f32,
    pub color: [u8; 4],
    /// Nothing of the text draws outside this rectangle.
    pub clip: Option<ScreenRect>,
}

/// A screen rectangle in logical points from the top left. `min > max` on an axis clips
/// everything.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

/// Why `UiShell::text_width` refused a measurement. Only what a single measurement can hit.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum TextWidthError {
    #[error("text size {size} must be finite and positive")]
    BadSize { size: f32 },
}

/// The alignment that names both the anchor's point on the screen and the matching point of the
/// text placed there, so the text grows away from the screen edge.
pub(crate) fn align(anchor: Anchor) -> egui::Align2 {
    match anchor {
        Anchor::TopLeft => egui::Align2::LEFT_TOP,
        Anchor::Top => egui::Align2::CENTER_TOP,
        Anchor::TopRight => egui::Align2::RIGHT_TOP,
        Anchor::Left => egui::Align2::LEFT_CENTER,
        Anchor::Center => egui::Align2::CENTER_CENTER,
        Anchor::Right => egui::Align2::RIGHT_CENTER,
        Anchor::BottomLeft => egui::Align2::LEFT_BOTTOM,
        Anchor::Bottom => egui::Align2::CENTER_BOTTOM,
        Anchor::BottomRight => egui::Align2::RIGHT_BOTTOM,
    }
}

/// Why `UiShell::set_texts` refused a list.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenTextError {
    #[error("screen text {index} has size {size}; a size must be finite and positive")]
    BadSize { index: usize, size: f32 },
    #[error("screen text {index} has a clip with a side that is not finite")]
    BadClip { index: usize },
}

/// Checks the invariant `paint` relies on: egui asserts on a font size that is not finite and
/// positive.
pub(crate) fn validate(texts: &[ScreenText]) -> Result<(), ScreenTextError> {
    for (index, t) in texts.iter().enumerate() {
        if !valid_size(t.size) {
            return Err(ScreenTextError::BadSize {
                index,
                size: t.size,
            });
        }
        if !t.clip.is_none_or(ScreenRect::is_finite) {
            return Err(ScreenTextError::BadClip { index });
        }
    }
    Ok(())
}

/// Whether egui can lay text out at `size`: it asserts on one that is not finite and positive.
pub(crate) fn valid_size(size: f32) -> bool {
    size.is_finite() && size > 0.0
}

impl ScreenRect {
    /// Whether every side is finite, which `clipped` relies on.
    pub(crate) fn is_finite(self) -> bool {
        self.min
            .iter()
            .chain(&self.max)
            .all(|side| side.is_finite())
    }
}

/// `painter` limited to `clip` within `screen`; `None` when that leaves no area, so the element
/// draws nothing. A missing clip leaves `painter` as it is.
pub(crate) fn clipped(
    painter: &egui::Painter,
    screen: egui::Rect,
    clip: Option<ScreenRect>,
) -> Option<egui::Painter> {
    let Some(clip) = clip else {
        return Some(painter.clone());
    };
    let rect = egui::Rect::from_min_max(clip.min.into(), clip.max.into()).intersect(screen);
    (rect.width() > 0.0 && rect.height() > 0.0).then(|| painter.with_clip_rect(rect))
}

/// The background layer game text and images paint on, under the console; within it, shapes
/// draw in paint order.
pub(crate) fn screen_layer() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Background,
        egui::Id::new("moho_ui_shell_screen"),
    )
}

/// Paints `texts`, which passed `validate`, on the background layer, under the console, and
/// returns the rectangle each one occupies.
pub(crate) fn paint(ctx: &egui::Context, texts: &[ScreenText]) -> Vec<egui::Rect> {
    let painter = ctx.layer_painter(screen_layer());
    let screen = ctx.content_rect();
    texts
        .iter()
        .map(|t| paint_one(&painter, screen, t, None))
        .collect()
}

/// Paints `texts` like [`paint`], each one with a widest width in points cut with an ellipsis
/// where it would pass it, and returns the rectangle each one occupies.
pub(crate) fn paint_cut(
    ctx: &egui::Context,
    texts: &[(&ScreenText, Option<f32>)],
) -> Vec<egui::Rect> {
    let painter = ctx.layer_painter(screen_layer());
    let screen = ctx.content_rect();
    texts
        .iter()
        .map(|(shown, widest)| paint_one(&painter, screen, shown, *widest))
        .collect()
}

fn paint_one(
    painter: &egui::Painter,
    screen: egui::Rect,
    shown: &ScreenText,
    widest: Option<f32>,
) -> egui::Rect {
    let [r, g, b, a] = shown.color;
    let align = align(shown.anchor);
    let colour = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    let font = egui::FontId::proportional(shown.size);
    let galley = match widest {
        None => painter.layout_no_wrap(shown.text.clone(), font, colour),
        Some(widest) => {
            let mut job =
                egui::text::LayoutJob::simple_singleline(shown.text.clone(), font, colour);
            job.wrap = egui::text::TextWrapping::truncate_at_width(widest.max(0.0));
            painter.layout_job(job)
        }
    };
    let rect = align.anchor_size(
        align.pos_in_rect(&screen) + egui::Vec2::from(shown.offset),
        galley.size(),
    );
    // A clipped-out text still occupies its rect, which callers lay out by.
    if let Some(clipped) = clipped(painter, screen, shown.clip) {
        clipped.galley(rect.min, galley, colour);
    }
    rect
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::*;
    use crate::console::Console;
    use crate::console::tests::Cmd;

    const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::Top,
        Anchor::TopRight,
        Anchor::Left,
        Anchor::Center,
        Anchor::Right,
        Anchor::BottomLeft,
        Anchor::Bottom,
        Anchor::BottomRight,
    ];

    #[derive(Debug)]
    struct Painted {
        text: String,
        size: f32,
        color: [u8; 4],
        rect: egui::Rect,
    }

    fn screen(width: f32, height: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))
    }

    fn input(screen_rect: egui::Rect) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(screen_rect),
            ..egui::RawInput::default()
        }
    }

    fn fps(text: &str, anchor: Anchor, offset: [f32; 2]) -> ScreenText {
        ScreenText {
            text: text.to_owned(),
            anchor,
            offset,
            size: 24.0,
            color: [255, 255, 255, 255],
            clip: None,
        }
    }

    fn collect(shape: &egui::Shape, out: &mut Vec<Painted>) {
        match shape {
            egui::Shape::Text(t) => {
                let section = &t.galley.job.sections[0];
                out.push(Painted {
                    text: t.galley.job.text.clone(),
                    size: section.format.font_id.size,
                    color: section.format.color.to_srgba_unmultiplied(),
                    rect: t.galley.rect.translate(t.pos.to_vec2()),
                });
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }

    fn painted(output: &egui::FullOutput) -> Vec<Painted> {
        let mut out = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut out);
        }
        out
    }

    fn pass(ctx: &egui::Context, size: egui::Rect, texts: &[ScreenText]) -> Vec<Painted> {
        let mut output = ctx.run_ui(input(size), |ui| {
            paint(ui.ctx(), texts);
        });
        let shapes = painted(&output);
        output.textures_delta.clear();
        shapes
    }

    /// The point of a rect that an anchor names: a screen's anchor point, or the part of a text's
    /// rect aligned to it.
    fn aligned_point(rect: egui::Rect, anchor: Anchor) -> egui::Pos2 {
        match anchor {
            Anchor::TopLeft => rect.left_top(),
            Anchor::Top => rect.center_top(),
            Anchor::TopRight => rect.right_top(),
            Anchor::Left => rect.left_center(),
            Anchor::Center => rect.center(),
            Anchor::Right => rect.right_center(),
            Anchor::BottomLeft => rect.left_bottom(),
            Anchor::Bottom => rect.center_bottom(),
            Anchor::BottomRight => rect.right_bottom(),
        }
    }

    #[test]
    fn drawn_text_is_in_the_frame_at_anchor_size_and_colour() {
        let ctx = egui::Context::default();
        let texts = [fps("30 / 30", Anchor::BottomRight, [-10.0, -12.0])];

        let shapes = pass(&ctx, screen(800.0, 600.0), &texts);

        assert_eq!(shapes.len(), 1, "{shapes:?}");
        let text = &shapes[0];
        assert_eq!(text.text, "30 / 30");
        assert_eq!(text.size, 24.0);
        assert_eq!(text.color, [255, 255, 255, 255]);
        assert!((text.rect.right() - 790.0).abs() <= 1.0, "{:?}", text.rect);
        assert!((text.rect.bottom() - 588.0).abs() <= 1.0, "{:?}", text.rect);
    }

    #[test]
    fn only_this_frames_text_is_drawn() {
        let ctx = egui::Context::default();
        let size = screen(800.0, 600.0);
        pass(
            &ctx,
            size,
            &[fps("30 / 30", Anchor::BottomRight, [-10.0, -10.0])],
        );

        let second = pass(
            &ctx,
            size,
            &[fps("29 / 30", Anchor::BottomRight, [-10.0, -10.0])],
        );

        let texts: Vec<&str> = second.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["29 / 30"]);
    }

    #[test]
    fn a_size_that_is_not_finite_and_positive_is_refused_by_index() {
        for size in [0.0, -5.0, f32::NAN, f32::INFINITY] {
            let good = fps("30 / 30", Anchor::Center, [0.0, 0.0]);
            let bad = ScreenText {
                size,
                ..good.clone()
            };

            let refused = validate(&[good, bad]);

            assert!(
                matches!(refused, Err(ScreenTextError::BadSize { index: 1, size: s }) if s.to_bits() == size.to_bits()),
                "size {size}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_clip_that_is_not_finite_is_refused_by_index() {
        let rect = |min: [f32; 2], max: [f32; 2]| Some(ScreenRect { min, max });
        let bad_clips = [
            rect([f32::NAN, 0.0], [10.0, 10.0]),
            rect([0.0, f32::NAN], [10.0, 10.0]),
            rect([0.0, 0.0], [f32::NAN, 10.0]),
            rect([0.0, 0.0], [10.0, f32::NAN]),
            rect([f32::NEG_INFINITY, 0.0], [10.0, 10.0]),
            rect([0.0, 0.0], [f32::INFINITY, 10.0]),
        ];
        for clip in bad_clips {
            let good = fps("30 / 30", Anchor::Center, [0.0, 0.0]);
            let bad = ScreenText {
                clip,
                ..good.clone()
            };

            let refused = validate(&[good, bad]);

            assert!(
                matches!(refused, Err(ScreenTextError::BadClip { index: 1 })),
                "clip {clip:?}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_finite_clip_is_accepted_even_when_it_is_empty() {
        let rect = |min, max| Some(ScreenRect { min, max });
        let clips = [
            rect([0.0, 0.0], [100.0, 100.0]),
            rect([300.0, 300.0], [200.0, 200.0]),
        ];
        for clip in clips {
            let text = ScreenText {
                clip,
                ..fps("30 / 30", Anchor::Center, [0.0, 0.0])
            };

            assert!(validate(&[text]).is_ok(), "clip {clip:?}");
        }
    }

    #[test]
    fn the_smallest_positive_size_is_accepted() {
        let text = ScreenText {
            size: f32::MIN_POSITIVE,
            ..fps("30 / 30", Anchor::Center, [0.0, 0.0])
        };

        assert!(validate(&[text]).is_ok());
    }

    #[test]
    fn frame_without_draws_holds_no_text() {
        let ctx = egui::Context::default();

        let shapes = pass(&ctx, screen(800.0, 600.0), &[]);

        assert!(shapes.is_empty(), "{shapes:?}");
    }

    #[test]
    fn anchored_text_keeps_its_offset_after_resize() {
        let ctx = egui::Context::default();
        let texts = [fps("30 / 30", Anchor::BottomRight, [-10.0, -12.0])];

        let before = pass(&ctx, screen(800.0, 600.0), &texts);
        let after = pass(&ctx, screen(1280.0, 720.0), &texts);

        assert_eq!(before.len(), 1, "{before:?}");
        assert_eq!(after.len(), 1, "{after:?}");
        assert!((before[0].rect.right() - 790.0).abs() <= 1.0);
        assert!((before[0].rect.bottom() - 588.0).abs() <= 1.0);
        assert!(
            (after[0].rect.right() - 1270.0).abs() <= 1.0,
            "{:?}",
            after[0].rect
        );
        assert!(
            (after[0].rect.bottom() - 708.0).abs() <= 1.0,
            "{:?}",
            after[0].rect
        );
    }

    #[test]
    fn text_paints_before_the_console() {
        let ctx = egui::Context::default();
        let (mut console, _) = Console::<Cmd>::new(&BTreeMap::new());
        console.open();
        let texts = [fps("30 / 30", Anchor::TopLeft, [0.0, 0.0])];

        let mut output = ctx.run_ui(input(screen(800.0, 600.0)), |ui| {
            paint(ui.ctx(), &texts);
            console.show(ui.ctx());
        });

        let mut order = Vec::new();
        for clipped in &output.shapes {
            let mut found = Vec::new();
            collect(&clipped.shape, &mut found);
            order.push(found.iter().any(|p| p.text == "30 / 30"));
        }
        output.textures_delta.clear();
        let first = order.iter().position(|&is_game_text| is_game_text);
        assert_eq!(
            first,
            Some(0),
            "game text is not the first shape: {order:?}"
        );
        assert!(order.len() > 1, "the console painted nothing after it");
    }

    #[test]
    fn translucent_colour_is_straight_alpha() {
        let ctx = egui::Context::default();
        let texts = [ScreenText {
            color: [255, 64, 0, 128],
            ..fps("ghost", Anchor::Center, [0.0, 0.0])
        }];

        let shapes = pass(&ctx, screen(800.0, 600.0), &texts);

        assert_eq!(shapes.len(), 1, "{shapes:?}");
        let expected = [255u8, 64, 0, 128];
        for (got, want) in shapes[0].color.iter().zip(expected) {
            assert!(
                got.abs_diff(want) <= 1,
                "{:?} vs {expected:?}",
                shapes[0].color
            );
        }
    }

    #[test]
    fn every_text_queued_this_frame_is_drawn() {
        let ctx = egui::Context::default();
        let size = screen(800.0, 600.0);
        let texts = [
            fps("alpha", Anchor::TopLeft, [0.0, 0.0]),
            fps("bravo", Anchor::Top, [0.0, 0.0]),
            fps("charlie", Anchor::BottomRight, [0.0, 0.0]),
        ];

        let shapes = pass(&ctx, size, &texts);

        let mut strings: Vec<&str> = shapes.iter().map(|p| p.text.as_str()).collect();
        strings.sort_unstable();
        assert_eq!(strings, ["alpha", "bravo", "charlie"]);
        for (text, anchor) in texts.iter().map(|t| (&t.text, t.anchor)) {
            let drawn = shapes.iter().find(|p| &p.text == text).expect("drawn");
            let at = aligned_point(drawn.rect, anchor);
            let want = aligned_point(size, anchor);
            assert!(
                (at.x - want.x).abs() <= 1.0 && (at.y - want.y).abs() <= 1.0,
                "{text}: {at:?} vs {want:?}"
            );
        }
    }

    #[test]
    fn offset_to_puts_the_anchors_point_at_the_point() {
        let screen = [800.0, 600.0];
        let point = [123.0, 45.0];
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(screen[0], screen[1]));

        for anchor in ALL {
            let offset = anchor.offset_to(point, screen);

            let anchor_point = align(anchor).pos_in_rect(&rect);
            assert!(
                (anchor_point.x + offset[0] - point[0]).abs() <= 1e-3
                    && (anchor_point.y + offset[1] - point[1]).abs() <= 1e-3,
                "{anchor:?}: anchor {anchor_point:?} + {offset:?} is not {point:?}"
            );
        }
        assert_eq!(Anchor::TopLeft.offset_to(point, screen), point);
        assert_eq!(
            Anchor::BottomRight.offset_to([790.0, 588.0], screen),
            [-10.0, -12.0]
        );
        assert_eq!(Anchor::Center.offset_to([400.0, 300.0], screen), [0.0, 0.0]);
    }

    proptest! {
        #[test]
        fn anchor_point_aligns_text(
            index in 0..ALL.len(),
            width in 200.0f32..3000.0,
            height in 200.0f32..2000.0,
            dx in -50.0f32..50.0,
            dy in -50.0f32..50.0,
        ) {
            let anchor = ALL[index];
            let ctx = egui::Context::default();
            let size = screen(width, height);
            let texts = [fps("30 / 30", anchor, [dx, dy])];

            let shapes = pass(&ctx, size, &texts);

            prop_assert_eq!(shapes.len(), 1);
            let point = aligned_point(size, anchor) + egui::vec2(dx, dy);
            let at = aligned_point(shapes[0].rect, anchor);
            prop_assert!((at.x - point.x).abs() <= 1.0, "{at:?} vs {point:?}");
            prop_assert!((at.y - point.y).abs() <= 1.0, "{at:?} vs {point:?}");
        }
    }
}

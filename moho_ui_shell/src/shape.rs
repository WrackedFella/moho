//! Game-drawn screen shapes: immediate-mode dots a game queues each frame and the shell paints.

use crate::text::{self, Anchor};

/// The widest dot radius, in logical points.
pub const MAX_DOT_RADIUS: f32 = 64.0;

/// One shape drawn over the game for a single frame; its bounding box is placed like a
/// [`ScreenImage`](crate::image::ScreenImage) (the anchor names the screen point and the box's
/// matching point).
///
/// `alpha` is an opacity multiplier, finite in `0..=1`.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenShape {
    pub shape: ShapeKind,
    pub anchor: Anchor,
    pub offset: [f32; 2],
    pub alpha: f32,
}

/// What a [`ScreenShape`] draws.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ShapeKind {
    Dot(Dot),
}

/// A filled circle; `rim` softens the fill's edge, centred on `radius`. The border is a crisp,
/// unblurred line drawn inside `radius`, so the fill's fade shows just outside it. Logical
/// points. Colours are straight-alpha sRGBA.
#[derive(Clone, Debug, PartialEq)]
pub struct Dot {
    pub radius: f32,
    pub rim: f32,
    pub fill: [u8; 4],
    pub border: Option<Border>,
}

/// A thin line drawn inside a dot's edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: [u8; 4],
}

/// Why `UiShell::set_shapes` refused a list.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenShapeError {
    #[error("screen shape {index} has alpha {alpha}; alpha must be finite in 0 to 1")]
    BadAlpha { index: usize, alpha: f32 },
    #[error("screen shape {index} is not a drawable dot")]
    BadDot { index: usize },
}

/// epaint's own margin: it narrows a blur wider than the rect's shortest side less twice the
/// border by more than this.
const BLUR_MARGIN: f32 = 0.1;

/// Slack on the rim limit, so a rim written as the limit itself (`7.9` for radius 5 and border
/// 1) is accepted although `0.1` is not exact in `f32`; far below any width a screen can show.
const RIM_EPSILON: f32 = 1e-4;

impl Dot {
    /// Whether `paint` draws this dot as described, with the rim at its full width.
    fn is_drawable(&self) -> bool {
        let border_width = self.border.map_or(0.0, |border| border.width);
        let finite_non_negative = |value: f32| value.is_finite() && value >= 0.0;
        self.radius.is_finite()
            && self.radius > 0.0
            && self.radius <= MAX_DOT_RADIUS
            && finite_non_negative(self.rim)
            && finite_non_negative(border_width)
            && self.rim <= 2.0 * (self.radius - border_width) - BLUR_MARGIN + RIM_EPSILON
    }
}

/// Checks the invariants `paint` relies on: each alpha finite in `0..=1` and each dot drawable
/// with its rim at full width.
pub(crate) fn validate(shapes: &[ScreenShape]) -> Result<(), ScreenShapeError> {
    for (index, shape) in shapes.iter().enumerate() {
        if !(0.0..=1.0).contains(&shape.alpha) {
            return Err(ScreenShapeError::BadAlpha {
                index,
                alpha: shape.alpha,
            });
        }
        match &shape.shape {
            ShapeKind::Dot(dot) if !dot.is_drawable() => {
                return Err(ScreenShapeError::BadDot { index });
            }
            ShapeKind::Dot(_) => {}
        }
    }
    Ok(())
}

/// Paints `shapes`, which passed `validate`, on the background layer; a shape at alpha 0 paints
/// nothing.
pub(crate) fn paint(ctx: &egui::Context, shapes: &[ScreenShape]) {
    let painter = ctx.layer_painter(text::screen_layer());
    // The screen the game was told (`UiShell::screen_points`), not `content_rect`, which egui
    // quantises and so would shift a dot placed by `Anchor::offset_to`.
    let screen = ctx
        .input(|input| input.raw.screen_rect)
        .unwrap_or_else(|| ctx.content_rect());
    let feather = 1.0 / ctx.pixels_per_point();
    for placed in shapes.iter().filter(|placed| placed.alpha > 0.0) {
        let align = text::align(placed.anchor);
        let at = align.pos_in_rect(&screen) + egui::Vec2::from(placed.offset);
        match &placed.shape {
            ShapeKind::Dot(dot) => {
                let (fill, border) = dot_shapes(dot, placed.alpha, align, at, feather);
                painter.add(fill);
                if let Some(border) = border {
                    painter.add(border);
                }
            }
        }
    }
}

/// The fill, and the border drawn over it when the dot has one.
///
/// The fill is a rounded rect over the dot's square whose blur feathers the edge by `rim`
/// points. The border is a second, unblurred stroke-only rect: a blurred stroke thinner than
/// its blur is feathered outward past the rect and, when the rect is shrunk to cancel that,
/// epaint narrows the blur or collapses the rect, so a wide rim could not be drawn with one
/// shape. `feather` is one physical pixel in points, the least epaint feathers a stroke by.
fn dot_shapes(
    dot: &Dot,
    alpha: f32,
    align: egui::Align2,
    at: egui::Pos2,
    feather: f32,
) -> (egui::epaint::RectShape, Option<egui::epaint::RectShape>) {
    let colour = |[r, g, b, a]: [u8; 4]| {
        egui::Color32::from_rgba_unmultiplied(r, g, b, a).gamma_multiply(alpha)
    };
    let square = align.anchor_size(at, egui::Vec2::splat(2.0 * dot.radius));
    // A corner radius of `u8::MAX` is clamped by epaint to half the side: a true circle.
    let circle = |rect, fill, stroke| {
        let mut shape = egui::epaint::RectShape::new(
            rect,
            egui::CornerRadius::same(u8::MAX),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        // A moving dot glides rather than snapping a pixel at a time.
        shape.round_to_pixels = Some(false);
        shape
    };
    let mut fill = circle(square, colour(dot.fill), egui::Stroke::NONE);
    fill.blur_width = dot.rim;
    // A zero-width stroke paints nothing and gets no feathering past the edge to cancel.
    let border = dot
        .border
        .filter(|border| border.width > 0.0)
        .map(|border| {
            // A stroke thinner than `feather` is drawn `feather` wide about its own centre, so
            // it is pulled in by half the shortfall to keep that centre where a `feather` wide
            // stroke ending at the edge would put it.
            let overshoot = ((feather - border.width) / 2.0).clamp(0.0, dot.radius);
            circle(
                square.shrink(overshoot),
                egui::Color32::TRANSPARENT,
                egui::Stroke::new(border.width, colour(border.color)),
            )
        });
    (fill, border)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use moho_render_api::{UiFrame, UiFrameSource, UiSource, UiVertex};
    use proptest::prelude::*;

    use super::*;
    use crate::console::Console;
    use crate::console::tests::Cmd;
    use crate::host::UiShell;
    use crate::layers::UiLayers;
    use crate::paint_map::to_ui_frame;

    const MAGENTA: [u8; 4] = [255, 0, 255, 255];

    fn dot(radius: f32, rim: f32, fill: [u8; 4], border: Option<Border>) -> Dot {
        Dot {
            radius,
            rim,
            fill,
            border,
        }
    }

    fn placed(dot: Dot) -> ScreenShape {
        ScreenShape {
            shape: ShapeKind::Dot(dot),
            anchor: Anchor::Center,
            offset: [0.0, 0.0],
            alpha: 1.0,
        }
    }

    fn simple() -> ScreenShape {
        placed(dot(5.0, 0.0, MAGENTA, None))
    }

    fn shell() -> UiShell<Cmd, ()> {
        let (console, _) = Console::new(&BTreeMap::new());
        UiShell::new(console)
    }

    /// Paints `shapes` on a screen of `points` at `ppp` and tessellates them; positions in the
    /// frame are in points.
    fn frame_of(shapes: &[ScreenShape], points: [f32; 2], ppp: f32) -> UiFrame {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(points[0], points[1]),
            )),
            viewports: std::iter::once((
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(ppp),
                    ..egui::ViewportInfo::default()
                },
            ))
            .collect(),
            ..egui::RawInput::default()
        };

        let output = ctx.run_ui(input, |ui| paint(ui.ctx(), shapes));

        assert_eq!(output.pixels_per_point, ppp, "the pass runs at the scale");
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        to_ui_frame(&primitives, output.textures_delta, output.pixels_per_point)
    }

    fn vertices(frame: &UiFrame) -> Vec<UiVertex> {
        frame
            .meshes
            .iter()
            .flat_map(|m| m.vertices.iter().copied())
            .collect()
    }

    fn bounds(vertices: &[UiVertex]) -> ([f32; 2], [f32; 2]) {
        assert!(!vertices.is_empty(), "nothing was painted");
        let min = vertices.iter().fold([f32::MAX; 2], |acc, v| {
            [acc[0].min(v.pos[0]), acc[1].min(v.pos[1])]
        });
        let max = vertices.iter().fold([f32::MIN; 2], |acc, v| {
            [acc[0].max(v.pos[0]), acc[1].max(v.pos[1])]
        });
        (min, max)
    }

    fn distance_from(vertex: &UiVertex, centre: [f32; 2]) -> f32 {
        (vertex.pos[0] - centre[0]).hypot(vertex.pos[1] - centre[1])
    }

    struct Once(Option<UiFrame>);

    impl UiFrameSource for Once {
        fn ui_frame(&mut self, _size_in_pixels: [u32; 2]) -> Option<UiFrame> {
            self.0.take()
        }
    }

    /// `frame` merged through `UiLayers`, so positions are in physical pixels.
    fn in_pixels(frame: UiFrame, size: [u32; 2]) -> UiFrame {
        let source: UiSource = Arc::new(Mutex::new(Once(Some(frame))));
        UiLayers::new(vec![source])
            .ui_frame(size)
            .expect("the layer drew")
    }

    proptest! {
        #[test]
        fn a_dot_centres_on_the_point_it_is_placed_at(
            width in 400.0f32..2000.0,
            height in 300.0f32..1200.0,
            fx in 0.05f32..0.95,
            fy in 0.05f32..0.95,
        ) {
            let screen = [width, height];
            let point = [width * fx, height * fy];
            let shape = ScreenShape {
                offset: Anchor::Center.offset_to(point, screen),
                ..placed(dot(
                    5.0,
                    2.0,
                    MAGENTA,
                    Some(Border { width: 1.0, color: [0, 0, 0, 255] }),
                ))
            };

            let frame = frame_of(&[shape], screen, 1.0);

            let (min, max) = bounds(&vertices(&frame));
            let centre = [f32::midpoint(min[0], max[0]), f32::midpoint(min[1], max[1])];
            // epaint's polygon circle is not mirrored about its centre at every sub-pixel
            // position, so its extreme vertices put the bounds' centre up to ~0.02 off; a pixel
            // snap would be off by up to 0.5.
            prop_assert!((centre[0] - point[0]).abs() <= 0.03, "{centre:?} vs {point:?}");
            prop_assert!((centre[1] - point[1]).abs() <= 0.03, "{centre:?} vs {point:?}");
        }
    }

    #[test]
    fn a_dot_draws_at_its_alpha() {
        // Premultiplied by the fill's alpha 200, then by the shape's alpha.
        for (alpha, expected) in [(1.0f32, [200u8, 0, 200, 200]), (0.5, [100, 0, 100, 100])] {
            let shape = ScreenShape {
                alpha,
                ..placed(dot(6.0, 2.0, [255, 0, 255, 200], None))
            };

            let frame = frame_of(&[shape], [200.0, 200.0], 1.0);

            let brightest = vertices(&frame)
                .into_iter()
                .max_by_key(|v| v.color[3])
                .expect("a vertex")
                .color;
            assert!(
                brightest
                    .iter()
                    .zip(expected)
                    .all(|(got, want)| got.abs_diff(want) <= 1),
                "alpha {alpha}: brightest vertex {brightest:?}, expected {expected:?} +- 1"
            );
        }
    }

    #[test]
    fn a_dot_at_alpha_zero_paints_no_mesh() {
        let shape = ScreenShape {
            alpha: 0.0,
            ..placed(dot(6.0, 2.0, [255, 0, 255, 200], None))
        };

        let frame = frame_of(&[shape], [200.0, 200.0], 1.0);

        assert!(frame.meshes.is_empty(), "alpha 0 painted a mesh");
        assert!(vertices(&frame).is_empty());
    }

    #[test]
    fn a_refused_list_after_a_valid_one_leaves_no_shapes() {
        let bad = [
            ScreenShape {
                alpha: 2.0,
                ..simple()
            },
            placed(dot(0.0, 0.0, MAGENTA, None)),
        ];
        for refused in bad {
            let mut shell = shell();
            shell
                .set_shapes(vec![simple()])
                .expect("a valid list is set");

            let result = shell.set_shapes(vec![simple(), refused]);

            assert!(result.is_err(), "the bad list was accepted");
            assert_eq!(shell.ui_frame([800, 600]), None);
        }
    }

    #[test]
    fn a_later_shape_in_the_list_paints_over_an_earlier_one() {
        let first = placed(dot(6.0, 0.0, [255, 0, 255, 255], None));
        let second = placed(dot(6.0, 0.0, [0, 255, 255, 255], None));

        let frame = frame_of(&[first, second], [200.0, 200.0], 1.0);

        let drawn = vertices(&frame);
        let last_first = drawn.iter().rposition(|v| v.color == [255, 0, 255, 255]);
        let first_second = drawn.iter().position(|v| v.color == [0, 255, 255, 255]);
        assert!(
            matches!((last_first, first_second), (Some(a), Some(b)) if a < b),
            "list order is not paint order: {last_first:?}, {first_second:?}"
        );
    }

    #[test]
    fn a_border_of_width_zero_is_accepted() {
        let mut shell = shell();
        let border = Border {
            width: 0.0,
            color: [0, 0, 0, 255],
        };

        let accepted = shell.set_shapes(vec![placed(dot(5.0, 0.0, MAGENTA, Some(border)))]);

        assert!(accepted.is_ok(), "{accepted:?}");
    }

    #[test]
    fn an_alpha_also_fades_the_border() {
        let border = Border {
            width: 2.0,
            color: [0, 0, 0, 255],
        };
        let shape = ScreenShape {
            alpha: 0.5,
            ..placed(dot(8.0, 0.0, [0, 0, 0, 0], Some(border)))
        };

        let frame = frame_of(&[shape], [200.0, 200.0], 1.0);

        let brightest = vertices(&frame)
            .iter()
            .map(|v| v.color[3])
            .max()
            .expect("the border painted");
        assert!(brightest.abs_diff(128) <= 1, "border alpha {brightest}");
    }

    #[test]
    fn an_alpha_outside_zero_to_one_is_refused_by_index() {
        for alpha in [-0.1, 1.1, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut shell = shell();
            let bad = ScreenShape { alpha, ..simple() };

            let refused = shell.set_shapes(vec![simple(), bad]);

            assert!(
                matches!(
                    refused,
                    Err(ScreenShapeError::BadAlpha { index: 1, alpha: a })
                        if a.to_bits() == alpha.to_bits()
                ),
                "alpha {alpha}: {refused:?}"
            );
            assert_eq!(
                shell.ui_frame([800, 600]),
                None,
                "alpha {alpha}: list left empty"
            );
        }
    }

    #[test]
    fn the_alpha_limits_zero_and_one_are_accepted() {
        for alpha in [0.0, 1.0] {
            let mut shell = shell();

            let accepted = shell.set_shapes(vec![ScreenShape { alpha, ..simple() }]);

            assert!(accepted.is_ok(), "alpha {alpha}: {accepted:?}");
        }
    }

    #[test]
    fn a_radius_not_finite_positive_or_over_the_limit_is_refused() {
        let radii = [
            0.0,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            MAX_DOT_RADIUS + 0.01,
            1000.0,
        ];
        for radius in radii {
            let mut shell = shell();
            let bad = placed(dot(radius, 0.0, MAGENTA, None));

            let refused = shell.set_shapes(vec![simple(), bad]);

            assert!(
                matches!(refused, Err(ScreenShapeError::BadDot { index: 1 })),
                "radius {radius}: {refused:?}"
            );
            assert_eq!(
                shell.ui_frame([800, 600]),
                None,
                "radius {radius}: list left empty"
            );
        }
    }

    #[test]
    fn the_largest_radius_and_a_tiny_one_are_accepted() {
        for radius in [MAX_DOT_RADIUS, f32::MIN_POSITIVE.max(0.1)] {
            let mut shell = shell();

            let accepted = shell.set_shapes(vec![placed(dot(radius, 0.0, MAGENTA, None))]);

            assert!(accepted.is_ok(), "radius {radius}: {accepted:?}");
        }
    }

    #[test]
    fn a_rim_or_border_width_not_finite_and_non_negative_is_refused() {
        let border = |width| {
            Some(Border {
                width,
                color: [0, 0, 0, 255],
            })
        };
        let bad_values = [-0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        for value in bad_values {
            let cases = [
                ("rim", dot(5.0, value, MAGENTA, None)),
                ("border width", dot(5.0, 0.0, MAGENTA, border(value))),
            ];
            for (what, bad) in cases {
                let mut shell = shell();

                let refused = shell.set_shapes(vec![simple(), placed(bad)]);

                assert!(
                    matches!(refused, Err(ScreenShapeError::BadDot { index: 1 })),
                    "{what} {value}: {refused:?}"
                );
            }
        }
    }

    #[test]
    fn a_rim_wider_than_the_dot_allows_is_refused() {
        let border = Some(Border {
            width: 1.0,
            color: [0, 0, 0, 255],
        });
        let cases = [
            ("border, at the limit", dot(5.0, 7.9, MAGENTA, border), true),
            (
                "border, past the limit",
                dot(5.0, 7.91, MAGENTA, border),
                false,
            ),
            ("border, far past", dot(5.0, 20.0, MAGENTA, border), false),
            ("no border, inside", dot(5.0, 9.8, MAGENTA, None), true),
            (
                "no border, past the limit",
                dot(5.0, 9.91, MAGENTA, None),
                false,
            ),
        ];
        for (name, wide, accepted) in cases {
            let mut shell = shell();

            let result = shell.set_shapes(vec![simple(), placed(wide)]);

            if accepted {
                assert!(result.is_ok(), "{name}: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(ScreenShapeError::BadDot { index: 1 })),
                    "{name}: {result:?}"
                );
            }
        }
    }

    #[test]
    fn a_dot_covers_the_same_share_at_any_scale() {
        let points = [1920.0, 1080.0];
        let shape = placed(dot(
            5.0,
            2.0,
            MAGENTA,
            Some(Border {
                width: 1.0,
                color: [20, 20, 20, 255],
            }),
        ));
        let at_1080p = in_pixels(
            frame_of(std::slice::from_ref(&shape), points, 1.0),
            [1920, 1080],
        );
        let at_4k = in_pixels(
            frame_of(std::slice::from_ref(&shape), points, 2.0),
            [3840, 2160],
        );

        let (min_1, max_1) = bounds(&vertices(&at_1080p));
        let (min_2, max_2) = bounds(&vertices(&at_4k));

        let share = |value: f32, pixels: f32| value / pixels;
        let pairs = [
            (share(min_1[0], 1920.0), share(min_2[0], 3840.0)),
            (share(min_1[1], 1080.0), share(min_2[1], 2160.0)),
            (share(max_1[0], 1920.0), share(max_2[0], 3840.0)),
            (share(max_1[1], 1080.0), share(max_2[1], 2160.0)),
        ];
        for (at_1x, at_2x) in pairs {
            assert!((at_1x - at_2x).abs() <= 1e-3, "{pairs:?}");
        }
        for axis in 0..2 {
            let (extent_1, extent_2) = (max_1[axis] - min_1[axis], max_2[axis] - min_2[axis]);
            assert!(
                (extent_2 - 2.0 * extent_1).abs() <= 0.25,
                "axis {axis}: {extent_2} px at 4K is not twice {extent_1} px at 1080p"
            );
        }
        // Diameter 2 * (radius 5 + half the 2 point rim).
        assert!(
            (max_1[0] - min_1[0] - 12.0).abs() <= 0.5,
            "the dot is {} px wide at 1080p, expected 12: {min_1:?} {max_1:?}",
            max_1[0] - min_1[0]
        );
    }

    #[test]
    fn a_dot_with_a_rim_fades_to_nothing_at_its_edge() {
        let (radius, rim) = (10.0, 4.0);
        let shape = placed(dot(radius, rim, [255, 0, 0, 255], None));
        let centre = [100.0, 100.0];

        let frame = frame_of(&[shape], [200.0, 200.0], 1.0);

        let drawn = vertices(&frame);
        let outermost = drawn
            .iter()
            .map(|v| distance_from(v, centre))
            .fold(0.0, f32::max);
        assert!(
            (outermost - (radius + rim / 2.0)).abs() <= 0.25,
            "the rim ends at {outermost}, expected about {}",
            radius + rim / 2.0
        );
        for v in drawn
            .iter()
            .filter(|v| distance_from(v, centre) >= outermost - 0.01)
        {
            assert_eq!(
                v.color[3], 0,
                "an outermost vertex at {:?} is visible",
                v.pos
            );
        }
        let full: Vec<_> = drawn.iter().filter(|v| v.color[3] == 255).collect();
        assert!(!full.is_empty(), "no vertex is fully opaque");
        for v in full {
            assert!(
                distance_from(v, centre) <= radius - rim / 2.0 + 0.25,
                "an opaque vertex at {:?} is out in the rim",
                v.pos
            );
        }
    }

    #[test]
    fn a_dot_with_no_fill_and_a_border_is_a_ring() {
        let centre = [100.0, 100.0];
        let inner = placed(dot(5.0, 0.0, [255, 0, 0, 255], None));
        let ring = placed(dot(
            9.0,
            0.0,
            [0, 0, 0, 0],
            Some(Border {
                width: 1.5,
                color: [0, 255, 0, 255],
            }),
        ));

        let frame = frame_of(&[inner, ring], [200.0, 200.0], 1.0);

        let visible: Vec<f32> = vertices(&frame)
            .iter()
            .filter(|v| v.color[3] > 0)
            .map(|v| distance_from(v, centre))
            .collect();
        let dots = visible.iter().filter(|d| **d <= 6.0).count();
        let ring_vertices: Vec<f32> = visible.iter().copied().filter(|d| *d > 6.0).collect();
        assert!(dots > 0, "the inner dot painted nothing: {visible:?}");
        assert!(!ring_vertices.is_empty(), "the ring painted nothing");
        for d in &ring_vertices {
            assert!(
                (7.0..=9.6).contains(d),
                "a ring vertex at {d} is outside 7.5 to 9 plus feathering: {ring_vertices:?}"
            );
        }
        assert!(
            // The opaque outer vertices are the border's outer edge less half a feather
            // (9 - 0.5); epaint's polygon circle sits a few thousandths inside it (8.4976).
            ring_vertices.iter().any(|d| *d >= 8.49),
            "the ring does not reach its radius: {ring_vertices:?}"
        );
        let outside_the_dot: Vec<[u8; 4]> = vertices(&frame)
            .iter()
            .filter(|v| v.color[3] > 0 && distance_from(v, centre) > 6.0)
            .map(|v| v.color)
            .collect();
        for [r, g, b, a] in &outside_the_dot {
            assert!(
                *r == 0 && *b == 0 && g == a,
                "a ring vertex is not the border's green: {outside_the_dot:?}"
            );
        }
        assert!(
            outside_the_dot.contains(&[0, 255, 0, 255]),
            "no ring vertex has the full border colour: {outside_the_dot:?}"
        );
        for mesh in &frame.meshes {
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let corners =
                    [triangle[0], triangle[1], triangle[2]].map(|i| &mesh.vertices[i as usize]);
                if corners.iter().all(|v| v.color[3] == 0) {
                    continue;
                }
                for step in 0..16 {
                    let angle = step as f32 * std::f32::consts::TAU / 16.0;
                    let sample = [
                        centre[0] + 6.25 * angle.cos(),
                        centre[1] + 6.25 * angle.sin(),
                    ];
                    assert!(
                        !in_triangle(sample, corners.map(|v| v.pos)),
                        "a visible triangle covers {sample:?}, between the dot and the ring"
                    );
                }
            }
        }
    }

    fn extent_of(dot: Dot) -> ([f32; 2], [f32; 2]) {
        bounds(&vertices(&frame_of(&[placed(dot)], [200.0, 200.0], 1.0)))
    }

    #[test]
    fn a_border_of_width_zero_spans_the_same_extent_as_no_border() {
        let zero = Some(Border {
            width: 0.0,
            color: [0, 0, 0, 255],
        });

        let with_border = extent_of(dot(5.0, 2.0, MAGENTA, zero));
        let without = extent_of(dot(5.0, 2.0, MAGENTA, None));

        for axis in 0..2 {
            assert!(
                (with_border.0[axis] - without.0[axis]).abs() <= 0.05
                    && (with_border.1[axis] - without.1[axis]).abs() <= 0.05,
                "{with_border:?} vs {without:?}"
            );
        }
        assert!(
            (without.1[0] - without.0[0] - 12.0).abs() <= 0.5,
            "{without:?}"
        );
    }

    #[test]
    fn a_rim_at_the_validation_limit_still_paints_its_full_width() {
        let thin = Some(Border {
            width: 1.0,
            color: [0, 0, 0, 255],
        });
        let thick = Some(Border {
            width: 3.0,
            color: [0, 0, 0, 255],
        });
        let cases = [
            ("thin border", dot(5.0, 7.9, MAGENTA, thin), 5.0 + 3.95),
            ("no border", dot(5.0, 9.8, MAGENTA, None), 5.0 + 4.9),
            ("thick border", dot(5.0, 3.9, MAGENTA, thick), 5.0 + 1.95),
        ];
        for (name, shape, outer) in cases {
            let mut shell = shell();
            shell
                .set_shapes(vec![placed(shape.clone())])
                .expect("accepted by validation");

            let (min, max) = extent_of(shape);

            for axis in 0..2 {
                let half = (max[axis] - min[axis]) / 2.0;
                assert!(
                    (half - outer).abs() <= 0.5,
                    "{name}: half extent {half}, expected {outer}: {min:?} {max:?}"
                );
            }
        }
    }

    #[test]
    fn a_border_thinner_than_a_pixel_still_paints_and_keeps_the_extent() {
        let (radius, width) = (5.0, 0.3);
        let shape = placed(dot(
            radius,
            0.0,
            [0, 0, 0, 0],
            Some(Border {
                width,
                color: [0, 255, 0, 255],
            }),
        ));
        let centre = [100.0, 100.0];
        for ppp in [1.0, 2.0] {
            let feather = 1.0 / ppp;

            let frame = frame_of(std::slice::from_ref(&shape), [200.0, 200.0], ppp);

            let drawn = vertices(&frame);
            assert!(
                drawn.iter().any(|v| v.color[3] > 0),
                "ppp {ppp}: the thin border vanished"
            );
            let outermost = drawn
                .iter()
                .map(|v| distance_from(v, centre))
                .fold(0.0, f32::max);
            assert!(
                (outermost - (radius + feather / 2.0)).abs() <= width,
                "ppp {ppp}: outer extent {outermost}, expected about {}",
                radius + feather / 2.0
            );
        }
    }

    fn in_triangle(p: [f32; 2], t: [[f32; 2]; 3]) -> bool {
        let side = |a: [f32; 2], b: [f32; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        let signs = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
        signs.iter().all(|s| *s >= 0.0) || signs.iter().all(|s| *s <= 0.0)
    }
}

//! Game-drawn screen shapes: immediate-mode dots a game queues each frame and the shell paints.

use crate::text::{self, Anchor, ScreenRect};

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
    /// Nothing of the shape draws outside this rectangle.
    pub clip: Option<ScreenRect>,
}

/// What a [`ScreenShape`] draws.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ShapeKind {
    Dot(Dot),
    Polygon(Polygon),
}

/// A convex outline, points in logical points relative to the shape's origin; its bounding box
/// is placed by `anchor` and `offset` like a dot's. Either winding.
#[derive(Clone, Debug, PartialEq)]
pub struct Polygon {
    pub points: Vec<[f32; 2]>,
    pub fill: [u8; 4],
    pub border: Option<InsetBorder>,
}

/// A line `width` thick whose outer edge runs `inset` inside the outline, along every edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InsetBorder {
    pub width: f32,
    pub inset: f32,
    pub color: [u8; 4],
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
    #[error("screen shape {index} is not a convex polygon")]
    NotConvex { index: usize },
    #[error("screen shape {index} has a border inset deeper than its outline allows")]
    BorderTooDeep { index: usize },
    #[error("screen shape {index} has a clip with a side that is not finite")]
    BadClip { index: usize },
}

/// epaint's own margin: it narrows a blur wider than the rect's shortest side less twice the
/// border by more than this.
const BLUR_MARGIN: f32 = 0.1;

/// Slack on the rim limit, so a rim written as the limit itself (`7.9` for radius 5 and border
/// 1) is accepted although `0.1` is not exact in `f32`; far below any width a screen can show.
const RIM_EPSILON: f32 = 1e-4;

fn finite_non_negative(value: f32) -> bool {
    value.is_finite() && value >= 0.0
}

impl Dot {
    /// Whether `paint` draws this dot as described, with the rim at its full width.
    fn is_drawable(&self) -> bool {
        let border_width = self.border.map_or(0.0, |border| border.width);
        self.radius.is_finite()
            && self.radius > 0.0
            && self.radius <= MAX_DOT_RADIUS
            && finite_non_negative(self.rim)
            && finite_non_negative(border_width)
            && self.rim <= 2.0 * (self.radius - border_width) - BLUR_MARGIN + RIM_EPSILON
    }
}

/// A shape that passed [`validate`], with its polygon geometry already worked out so `paint`
/// only places it.
pub(crate) struct Checked {
    anchor: Anchor,
    offset: [f32; 2],
    alpha: f32,
    clip: Option<ScreenRect>,
    drawn: Drawn,
}

enum Drawn {
    Dot(Dot),
    Polygon(Outline),
}

/// Checks the invariants `paint` relies on: each alpha finite in `0..=1`, each dot drawable
/// with its rim at full width, and each polygon convex with a border that fits. Returns the
/// shapes ready to paint.
pub(crate) fn validate(shapes: Vec<ScreenShape>) -> Result<Vec<Checked>, ScreenShapeError> {
    shapes
        .into_iter()
        .enumerate()
        .map(|(index, shape)| {
            if !(0.0..=1.0).contains(&shape.alpha) {
                return Err(ScreenShapeError::BadAlpha {
                    index,
                    alpha: shape.alpha,
                });
            }
            if !shape.clip.is_none_or(ScreenRect::is_finite) {
                return Err(ScreenShapeError::BadClip { index });
            }
            let drawn = match shape.shape {
                ShapeKind::Dot(dot) if !dot.is_drawable() => {
                    return Err(ScreenShapeError::BadDot { index });
                }
                ShapeKind::Dot(dot) => Drawn::Dot(dot),
                ShapeKind::Polygon(polygon) => {
                    Drawn::Polygon(Outline::new(&polygon).map_err(|fault| match fault {
                        Fault::NotConvex => ScreenShapeError::NotConvex { index },
                        Fault::BorderTooDeep => ScreenShapeError::BorderTooDeep { index },
                    })?)
                }
            };
            Ok(Checked {
                anchor: shape.anchor,
                offset: shape.offset,
                alpha: shape.alpha,
                clip: shape.clip,
                drawn,
            })
        })
        .collect()
}

/// The shortest an inset border's edge may be, in points: below it the path has collapsed to
/// a point, whatever rounding left of it.
const MIN_BORDER_EDGE: f64 = 1e-3;

/// Why a polygon cannot be drawn.
#[derive(Debug)]
enum Fault {
    NotConvex,
    BorderTooDeep,
}

/// A polygon's drawn geometry, relative to its origin: the outline wound clockwise on screen and
/// the path the inset border strokes.
struct Outline {
    points: Vec<egui::Pos2>,
    bounds: egui::Rect,
    fill: [u8; 4],
    border: Option<BorderPath>,
}

/// The path an inset border strokes, with the line it strokes it in.
struct BorderPath {
    path: Vec<egui::Pos2>,
    width: f32,
    color: [u8; 4],
}

impl Outline {
    /// Turns the polygon into its drawn geometry, or says why it has none.
    ///
    /// The outline needs 3 or more finite points with no zero-length edge, every turn the same
    /// way (a straight continuation is allowed, a reversal is not) and the turns summing to one
    /// full turn, which a star's do not. The border needs its offset edges to keep their
    /// direction.
    fn new(polygon: &Polygon) -> Result<Self, Fault> {
        let wound = Self::wound(&polygon.points)?;
        let border = polygon
            .border
            .map(|border| {
                Self::inset_path(&wound, border).map(|path| BorderPath {
                    path: to_points(&path),
                    width: border.width,
                    color: border.color,
                })
            })
            .transpose()?;
        let points = to_points(&wound);
        Ok(Self {
            bounds: egui::Rect::from_points(&points),
            points,
            fill: polygon.fill,
            border,
        })
    }

    /// The points as `f64`, wound so every turn is positive (clockwise with y down), once
    /// checked to be a convex outline.
    fn wound(points: &[[f32; 2]]) -> Result<Vec<[f64; 2]>, Fault> {
        let count = points.len();
        if count < 3 || !points.iter().flatten().all(|c| c.is_finite()) {
            return Err(Fault::NotConvex);
        }
        let mut wide: Vec<[f64; 2]> = points
            .iter()
            .map(|p| [f64::from(p[0]), f64::from(p[1])])
            .collect();
        let edge = |i: usize| {
            let (a, b) = (wide[i], wide[(i + 1) % count]);
            [b[0] - a[0], b[1] - a[1]]
        };
        let mut total = 0.0;
        let mut turns = Vec::with_capacity(count);
        for i in 0..count {
            let (e, next) = (edge(i), edge((i + 1) % count));
            if e == [0.0, 0.0] {
                return Err(Fault::NotConvex);
            }
            let (cross, dot) = (
                e[0] * next[1] - e[1] * next[0],
                e[0] * next[0] + e[1] * next[1],
            );
            // A reversal on itself has no side to turn to.
            if cross == 0.0 && dot < 0.0 {
                return Err(Fault::NotConvex);
            }
            let turn = cross.atan2(dot);
            total += turn;
            turns.push(turn);
        }
        let side = total.signum();
        let full_turn = (total.abs() - std::f64::consts::TAU).abs() <= 1e-6;
        if !full_turn || turns.iter().any(|turn| turn * side < 0.0) {
            return Err(Fault::NotConvex);
        }
        if total < 0.0 {
            wide.reverse();
        }
        Ok(wide)
    }

    /// The closed path `width` thick strokes so its outer edge runs `inset` inside `outline`:
    /// each edge offset inward by `inset + width / 2`, neighbours joined at their intersection.
    fn inset_path(outline: &[[f64; 2]], border: InsetBorder) -> Result<Vec<[f64; 2]>, Fault> {
        // A border that is not a finite, non-negative width at a finite, non-negative inset has
        // no path to stroke; the only error that names a border is the depth one.
        if !(finite_non_negative(border.width) && finite_non_negative(border.inset)) {
            return Err(Fault::BorderTooDeep);
        }
        let depth = f64::from(border.inset) + f64::from(border.width) / 2.0;
        let count = outline.len();
        // The inward normal of edge `i`: the interior lies to the left of a positive turn.
        let normal = |i: usize| {
            let (a, b) = (outline[i], outline[(i + 1) % count]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let length = dx.hypot(dy);
            [-dy / length, dx / length]
        };
        let path: Vec<[f64; 2]> = (0..count)
            .map(|i| {
                let (before, after) = (normal((i + count - 1) % count), normal(i));
                let scale = depth / (1.0 + before[0] * after[0] + before[1] * after[1]);
                [
                    outline[i][0] + (before[0] + after[0]) * scale,
                    outline[i][1] + (before[1] + after[1]) * scale,
                ]
            })
            .collect();
        for i in 0..count {
            let (a, b) = (outline[i], outline[(i + 1) % count]);
            let (p, q) = (path[i], path[(i + 1) % count]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            // The offset edge's length along the outline edge's direction: negative once the
            // edge has reversed, and rounding noise near zero where it has collapsed.
            let along = (dx * (q[0] - p[0]) + dy * (q[1] - p[1])) / dx.hypot(dy);
            if along <= MIN_BORDER_EDGE {
                return Err(Fault::BorderTooDeep);
            }
        }
        Ok(path)
    }
}

/// Validates `shapes` and paints them; the tests' way to draw a list that must be valid.
#[cfg(test)]
fn paint(ctx: &egui::Context, shapes: &[ScreenShape]) {
    let checked = validate(shapes.to_vec()).expect("the test's shapes are valid");
    paint_checked(ctx, &checked);
}

/// Paints `shapes` on the background layer; a shape at alpha 0 paints nothing.
pub(crate) fn paint_checked(ctx: &egui::Context, shapes: &[Checked]) {
    let painter = ctx.layer_painter(text::screen_layer());
    // The screen the game was told (`UiShell::screen_points`), not `content_rect`, which egui
    // quantises and so would shift a dot placed by `Anchor::offset_to`.
    let screen = ctx
        .input(|input| input.raw.screen_rect)
        .unwrap_or_else(|| ctx.content_rect());
    let feather = 1.0 / ctx.pixels_per_point();
    for placed in shapes.iter().filter(|placed| placed.alpha > 0.0) {
        let Some(painter) = text::clipped(&painter, screen, placed.clip) else {
            continue;
        };
        let align = text::align(placed.anchor);
        let at = align.pos_in_rect(&screen) + egui::Vec2::from(placed.offset);
        match &placed.drawn {
            Drawn::Dot(dot) => {
                let (fill, border) = dot_shapes(dot, placed.alpha, align, at, feather);
                painter.add(fill);
                if let Some(border) = border {
                    painter.add(border);
                }
            }
            Drawn::Polygon(outline) => paint_polygon(&painter, outline, placed.alpha, align, at),
        }
    }
}

fn to_points(path: &[[f64; 2]]) -> Vec<egui::Pos2> {
    path.iter()
        .map(|p| egui::pos2(p[0] as f32, p[1] as f32))
        .collect()
}

/// A straight-alpha sRGBA colour with its opacity scaled by `alpha`.
fn tint([r, g, b, a]: [u8; 4], alpha: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, a).gamma_multiply(alpha)
}

/// The convex fill, and the border stroked over it when the polygon has one, with the outline's
/// bounding box placed at `at` by `align`.
fn paint_polygon(
    painter: &egui::Painter,
    outline: &Outline,
    alpha: f32,
    align: egui::Align2,
    at: egui::Pos2,
) {
    let colour = |rgba| tint(rgba, alpha);
    let shift = align.anchor_size(at, outline.bounds.size()).min - outline.bounds.min;
    let moved = |points: &[egui::Pos2]| points.iter().map(|p| *p + shift).collect::<Vec<_>>();
    painter.add(egui::epaint::PathShape::convex_polygon(
        moved(&outline.points),
        colour(outline.fill),
        egui::Stroke::NONE,
    ));
    if let Some(border) = &outline.border
        && border.width > 0.0
    {
        painter.add(egui::epaint::PathShape::closed_line(
            moved(&border.path),
            egui::Stroke::new(border.width, colour(border.color)),
        ));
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
    let colour = |rgba| tint(rgba, alpha);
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
            clip: None,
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

    const CYAN: [u8; 4] = [0, 200, 200, 255];

    /// A 100 point square with its four corners cut by 20 points, clockwise on screen.
    fn cut_corner() -> Vec<[f32; 2]> {
        vec![
            [20.0, 0.0],
            [80.0, 0.0],
            [100.0, 20.0],
            [100.0, 80.0],
            [80.0, 100.0],
            [20.0, 100.0],
            [0.0, 80.0],
            [0.0, 20.0],
        ]
    }

    fn light_border(width: f32, inset: f32) -> Option<InsetBorder> {
        Some(InsetBorder {
            width,
            inset,
            color: [230, 230, 230, 255],
        })
    }

    /// A polygon whose bounding box's top left sits at (100, 100).
    fn panel(points: Vec<[f32; 2]>, fill: [u8; 4], border: Option<InsetBorder>) -> ScreenShape {
        ScreenShape {
            shape: ShapeKind::Polygon(Polygon {
                points,
                fill,
                border,
            }),
            anchor: Anchor::TopLeft,
            offset: [100.0, 100.0],
            alpha: 1.0,
            clip: None,
        }
    }

    fn square() -> Vec<[f32; 2]> {
        vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]]
    }

    fn collect_paths<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::epaint::PathShape>) {
        match shape {
            egui::Shape::Path(path) => out.push(path),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_paths(s, out)),
            _ => {}
        }
    }

    /// The closed paths `paint` hands egui for `shapes` at a 1000 by 800 point screen.
    fn stroked_paths(shapes: &[ScreenShape], width: f32) -> Vec<Vec<egui::Pos2>> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 800.0),
            )),
            ..egui::RawInput::default()
        };

        let mut output = ctx.run_ui(input, |ui| paint(ui.ctx(), shapes));
        output.textures_delta.clear();

        let mut paths = Vec::new();
        for clipped in &output.shapes {
            collect_paths(&clipped.shape, &mut paths);
        }
        paths
            .into_iter()
            .filter(|path| path.closed && (path.stroke.width - width).abs() <= 1e-4)
            .map(|path| path.points.clone())
            .collect()
    }

    fn cross(a: [f32; 2], b: [f32; 2]) -> f32 {
        a[0] * b[1] - a[1] * b[0]
    }

    #[test]
    fn a_polygons_fill_draws_at_its_opacity() {
        // Fill alpha 140 is 55 % of 255, then the shape's own alpha.
        for (alpha, expected) in [(1.0f32, 140u8), (0.5, 70)] {
            let shape = ScreenShape {
                alpha,
                ..panel(cut_corner(), [10, 20, 30, 140], None)
            };

            let frame = frame_of(&[shape], [400.0, 400.0], 1.0);

            let drawn = vertices(&frame);
            assert!(
                !drawn.is_empty(),
                "alpha {alpha}: the panel painted nothing"
            );
            let brightest = drawn.iter().map(|v| v.color[3]).max().expect("a vertex");
            assert!(
                brightest.abs_diff(expected) <= 1,
                "alpha {alpha}: the interior is alpha {brightest}, expected {expected} +- 1"
            );
        }
    }

    #[test]
    fn an_inset_border_runs_inside_every_edge() {
        let (width, inset) = (1.0, 2.0);
        let shape = panel(cut_corner(), [10, 10, 10, 140], light_border(width, inset));
        let outline: Vec<[f32; 2]> = cut_corner()
            .iter()
            .map(|p| [p[0] + 100.0, p[1] + 100.0])
            .collect();

        let paths = stroked_paths(&[shape], width);

        assert_eq!(paths.len(), 1, "one closed border path: {paths:?}");
        let stroke: Vec<[f32; 2]> = paths[0].iter().map(|p| [p.x, p.y]).collect();
        assert_eq!(stroke.len(), 8, "one border edge per outline edge");
        let want = inset + width / 2.0;
        let centroid = [
            outline.iter().map(|p| p[0]).sum::<f32>() / 8.0,
            outline.iter().map(|p| p[1]).sum::<f32>() / 8.0,
        ];
        let mut matched = [false; 8];
        for i in 0..8 {
            let (a, b) = (stroke[i], stroke[(i + 1) % 8]);
            let direction = [b[0] - a[0], b[1] - a[1]];
            let length = direction[0].hypot(direction[1]);
            let unit = [direction[0] / length, direction[1] / length];
            let edge = (0..8).find(|&j| {
                let (p, q) = (outline[j], outline[(j + 1) % 8]);
                let along = [q[0] - p[0], q[1] - p[1]];
                let along_length = along[0].hypot(along[1]);
                let along_unit = [along[0] / along_length, along[1] / along_length];
                let parallel = cross(unit, along_unit).abs() <= 1e-3;
                let side = |point: [f32; 2]| cross(along_unit, [point[0] - p[0], point[1] - p[1]]);
                parallel
                    && (side(a).abs() - want).abs() <= 0.01
                    && side(a).signum() == side(centroid).signum()
            });
            let edge = edge.unwrap_or_else(|| {
                panic!("border edge {i} {a:?}..{b:?} is not {want} inside any outline edge")
            });
            assert!(
                !matched[edge],
                "two border edges follow outline edge {edge}"
            );
            matched[edge] = true;
        }
    }

    #[test]
    fn a_polygon_draws_the_same_in_either_winding() {
        let mut reversed = cut_corner();
        reversed.reverse();
        let border = light_border(1.0, 2.0);
        let clockwise = panel(cut_corner(), [10, 20, 30, 140], border);
        let counter = panel(reversed, [10, 20, 30, 140], border);

        let first = frame_of(&[clockwise], [400.0, 400.0], 1.0);
        let second = frame_of(&[counter], [400.0, 400.0], 1.0);

        assert!(!vertices(&first).is_empty(), "the panel painted nothing");
        // The vertex order may start at another corner; the set of vertices may not differ.
        let sorted = |frame: &UiFrame| {
            let mut keys: Vec<([i32; 2], [u8; 4])> = vertices(frame)
                .iter()
                .map(|v| {
                    (
                        [
                            (v.pos[0] * 100.0).round() as i32,
                            (v.pos[1] * 100.0).round() as i32,
                        ],
                        v.color,
                    )
                })
                .collect();
            keys.sort_unstable();
            keys
        };
        assert_eq!(sorted(&first), sorted(&second));
    }

    #[test]
    fn a_polygon_that_is_not_convex_is_refused_by_index() {
        let star: Vec<[f32; 2]> = (0..5)
            .map(|i| {
                let angle = (90.0 + 144.0 * i as f32).to_radians();
                [50.0 + 50.0 * angle.cos(), 50.0 - 50.0 * angle.sin()]
            })
            .collect();
        let cases = [
            (
                "a reflex point",
                vec![
                    [0.0, 0.0],
                    [100.0, 0.0],
                    [50.0, 50.0],
                    [100.0, 100.0],
                    [0.0, 100.0],
                ],
            ),
            ("a star", star),
            (
                "a bow tie",
                vec![[0.0, 0.0], [100.0, 100.0], [100.0, 0.0], [0.0, 100.0]],
            ),
        ];
        for (name, points) in cases {
            let mut shell = shell();
            let bad = panel(points, [10, 20, 30, 140], None);

            let refused = shell.set_shapes(vec![simple(), bad]);

            assert!(
                matches!(refused, Err(ScreenShapeError::NotConvex { index: 1 })),
                "{name}: {refused:?}"
            );
            assert_eq!(
                shell.ui_frame([800, 600]),
                None,
                "{name}: nothing draws next frame"
            );
        }
    }

    #[test]
    fn too_few_points_a_zero_edge_or_non_finite_points_are_refused() {
        let cases = [
            ("no points", vec![]),
            ("one point", vec![[0.0, 0.0]]),
            ("two points", vec![[0.0, 0.0], [100.0, 0.0]]),
            (
                "a repeated point",
                vec![[0.0, 0.0], [100.0, 0.0], [100.0, 0.0], [100.0, 100.0]],
            ),
            (
                "the first point repeated at the end",
                vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 0.0]],
            ),
            (
                "three points on a line",
                vec![[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]],
            ),
            (
                "a NaN coordinate",
                vec![[0.0, 0.0], [f32::NAN, 0.0], [100.0, 100.0]],
            ),
            (
                "an infinite coordinate",
                vec![[0.0, 0.0], [100.0, f32::INFINITY], [100.0, 100.0]],
            ),
        ];
        for (name, points) in cases {
            let mut shell = shell();
            let bad = panel(points, [10, 20, 30, 140], None);

            let refused = shell.set_shapes(vec![simple(), bad]);

            assert!(
                matches!(refused, Err(ScreenShapeError::NotConvex { index: 1 })),
                "{name}: {refused:?}"
            );
            assert_eq!(shell.ui_frame([800, 600]), None, "{name}: list left empty");
        }
    }

    #[test]
    fn a_convex_polygon_is_accepted_in_either_winding_with_collinear_points() {
        let triangle = vec![[0.0, 0.0], [100.0, 0.0], [50.0, 80.0]];
        let mut square_with_midpoints = vec![
            [0.0, 0.0],
            [50.0, 0.0],
            [100.0, 0.0],
            [100.0, 100.0],
            [0.0, 100.0],
        ];
        let mut counter = cut_corner();
        counter.reverse();
        let mut cases = vec![
            ("triangle", triangle),
            ("cut corners", cut_corner()),
            ("cut corners counter-clockwise", counter),
            ("collinear midpoint", square_with_midpoints.clone()),
        ];
        square_with_midpoints.reverse();
        cases.push(("collinear midpoint reversed", square_with_midpoints));
        for (name, points) in cases {
            let mut shell = shell();

            let accepted = shell.set_shapes(vec![panel(points, [10, 20, 30, 140], None)]);

            assert!(accepted.is_ok(), "{name}: {accepted:?}");
        }
    }

    #[test]
    fn an_inset_deeper_than_the_outline_is_refused() {
        // The square's edges meet 50 points in; the cut-corner's diagonal edges vanish by an
        // offset of about 34.
        let cases = [
            ("a square, far too deep", square(), 2.0, 60.0, false),
            ("a square, within", square(), 2.0, 40.0, true),
            (
                "cut corners, diagonals reversed",
                cut_corner(),
                2.0,
                34.0,
                false,
            ),
            ("cut corners, within", cut_corner(), 2.0, 30.0, true),
        ];
        for (name, points, width, inset, accepted) in cases {
            let mut shell = shell();
            let bordered = panel(points, [10, 20, 30, 140], light_border(width, inset));

            let result = shell.set_shapes(vec![simple(), bordered]);

            if accepted {
                assert!(result.is_ok(), "{name}: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(ScreenShapeError::BorderTooDeep { index: 1 })),
                    "{name}: {result:?}"
                );
                assert_eq!(shell.ui_frame([800, 600]), None, "{name}: list left empty");
            }
        }
    }

    #[test]
    fn a_border_width_or_inset_negative_or_not_finite_is_refused() {
        let bad_values = [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
        for value in bad_values {
            let cases = [
                ("width", light_border(value, 2.0)),
                ("inset", light_border(2.0, value)),
            ];
            for (what, border) in cases {
                let mut shell = shell();
                let bad = panel(square(), CYAN, border);

                let refused = shell.set_shapes(vec![simple(), bad]);

                assert!(
                    matches!(refused, Err(ScreenShapeError::BorderTooDeep { index: 1 })),
                    "{what} {value}: {refused:?}"
                );
                assert_eq!(
                    shell.ui_frame([800, 600]),
                    None,
                    "{what} {value}: list left empty"
                );
            }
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
            for bad in [
                ScreenShape { clip, ..simple() },
                ScreenShape {
                    clip,
                    ..panel(cut_corner(), CYAN, None)
                },
            ] {
                let mut shell = shell();

                let refused = shell.set_shapes(vec![simple(), bad]);

                assert!(
                    matches!(refused, Err(ScreenShapeError::BadClip { index: 1 })),
                    "clip {clip:?}: {refused:?}"
                );
                assert_eq!(shell.ui_frame([800, 600]), None, "clip {clip:?}");
            }
        }
    }

    #[test]
    fn a_border_whose_path_collapses_to_a_point_is_refused_and_just_under_is_accepted() {
        // The inradius of the square is 50; of the 40 by 30 right triangle (hypotenuse 50) it is
        // (40 + 30 - 50) / 2 = 10.
        let triangle = vec![[0.0, 0.0], [40.0, 0.0], [0.0, 30.0]];
        let cases = [
            ("square at its inradius", square(), 49.0, false),
            ("square just under", square(), 48.9, true),
            ("triangle at its inradius", triangle.clone(), 9.0, false),
            ("triangle just under", triangle, 8.9, true),
        ];
        for (name, points, inset, accepted) in cases {
            let mut shell = shell();
            let bordered = panel(points, CYAN, light_border(2.0, inset));

            let result = shell.set_shapes(vec![simple(), bordered]);

            if accepted {
                assert!(result.is_ok(), "{name}: {result:?}");
            } else {
                assert!(
                    matches!(result, Err(ScreenShapeError::BorderTooDeep { index: 1 })),
                    "{name}: {result:?}"
                );
                assert_eq!(shell.ui_frame([800, 600]), None, "{name}: list left empty");
            }
        }
    }

    #[test]
    fn a_border_within_rounding_of_collapsing_is_refused_on_outlines_with_irrational_coordinates() {
        let hexagon: Vec<[f32; 2]> = (0..6)
            .map(|i| {
                let angle = (60.0 * i as f32).to_radians();
                [100.0 + 100.0 * angle.cos(), 100.0 + 100.0 * angle.sin()]
            })
            .collect();
        let side = 120.0f32;
        let triangle = vec![
            [0.0, 0.0],
            [side, 0.0],
            [side / 2.0, side * 3.0f32.sqrt() / 2.0],
        ];
        // Each outline's inradius, from its own f32 coordinates: the distance from the centroid
        // to the first edge.
        let inradius = |points: &[[f32; 2]]| {
            let centre = [
                points.iter().map(|p| p[0]).sum::<f32>() / points.len() as f32,
                points.iter().map(|p| p[1]).sum::<f32>() / points.len() as f32,
            ];
            let (a, b) = (points[0], points[1]);
            let along = [b[0] - a[0], b[1] - a[1]];
            let length = along[0].hypot(along[1]);
            cross(along, [centre[0] - a[0], centre[1] - a[1]]).abs() / length
        };
        let width = 2.0;
        for (name, points) in [("hexagon", hexagon), ("triangle", triangle)] {
            let radius = inradius(&points);
            let cases = [
                ("at the inradius", radius - width / 2.0, false),
                ("1e-5 under it", radius - width / 2.0 - 1e-5, false),
                ("0.1 under it", radius - width / 2.0 - 0.1, true),
            ];
            for (when, inset, accepted) in cases {
                let mut shell = shell();
                let bordered = panel(points.clone(), CYAN, light_border(width, inset));

                let result = shell.set_shapes(vec![simple(), bordered]);

                if accepted {
                    assert!(result.is_ok(), "{name} {when}: {result:?}");
                } else {
                    assert!(
                        matches!(result, Err(ScreenShapeError::BorderTooDeep { index: 1 })),
                        "{name} {when}: {result:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_refused_polygon_reports_its_own_index_amid_valid_dots_and_leaves_none() {
        let closed_by_repeat = vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 0.0]];
        for (name, points) in [
            ("a closing point", closed_by_repeat),
            (
                "a bow tie",
                vec![[0.0, 0.0], [100.0, 100.0], [100.0, 0.0], [0.0, 100.0]],
            ),
        ] {
            let mut shell = shell();
            shell
                .set_shapes(vec![simple()])
                .expect("a valid list is set");

            let refused = shell.set_shapes(vec![
                simple(),
                simple(),
                panel(points, CYAN, None),
                simple(),
            ]);

            assert!(
                matches!(refused, Err(ScreenShapeError::NotConvex { index: 2 })),
                "{name}: {refused:?}"
            );
            assert_eq!(
                shell.ui_frame([800, 600]),
                None,
                "{name}: the earlier valid list is gone too"
            );
        }
    }

    #[test]
    fn an_empty_clip_draws_nothing() {
        let empty = ScreenRect {
            min: [300.0, 300.0],
            max: [200.0, 200.0],
        };
        let shapes = [
            ("a polygon", panel(cut_corner(), CYAN, None)),
            ("a dot", placed(dot(6.0, 0.0, MAGENTA, None))),
        ];
        for (name, shape) in shapes {
            let unclipped = frame_of(std::slice::from_ref(&shape), [400.0, 400.0], 1.0);
            let clipped = ScreenShape {
                clip: Some(empty),
                ..shape
            };

            let frame = frame_of(&[clipped], [400.0, 400.0], 1.0);

            assert!(
                !vertices(&unclipped).is_empty(),
                "{name}: it paints without the clip"
            );
            assert!(
                frame.meshes.iter().all(|m| m.vertices.is_empty()),
                "{name}: a clip with min past max still drew {:?}",
                frame.meshes
            );
        }
    }

    #[test]
    fn a_polygon_covers_the_same_share_at_any_scale() {
        let points = [1920.0, 1080.0];
        let shape = panel(cut_corner(), [10, 20, 30, 140], light_border(1.0, 2.0));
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
                (extent_2 - 2.0 * extent_1).abs() <= 1.5,
                "axis {axis}: {extent_2} px at 4K is not twice {extent_1} px at 1080p"
            );
        }
        // The 100 point outline plus the fill's one pixel feather.
        assert!(
            (max_1[0] - min_1[0] - 100.0).abs() <= 1.5,
            "the panel is {} px wide at 1080p, expected 100: {min_1:?} {max_1:?}",
            max_1[0] - min_1[0]
        );
    }

    #[test]
    fn an_alpha_also_fades_the_inset_border() {
        let shape = ScreenShape {
            alpha: 0.5,
            ..panel(
                cut_corner(),
                [0, 0, 0, 0],
                Some(InsetBorder {
                    width: 2.0,
                    inset: 1.0,
                    color: [0, 255, 0, 255],
                }),
            )
        };

        let frame = frame_of(&[shape], [400.0, 400.0], 1.0);

        let brightest = vertices(&frame)
            .iter()
            .map(|v| v.color[3])
            .max()
            .expect("the border painted");
        assert!(brightest.abs_diff(128) <= 1, "border alpha {brightest}");
    }

    #[test]
    fn a_polygon_at_alpha_zero_paints_nothing() {
        let shape = ScreenShape {
            alpha: 0.0,
            ..panel(cut_corner(), CYAN, light_border(1.0, 2.0))
        };

        let frame = frame_of(&[shape], [400.0, 400.0], 1.0);

        assert!(vertices(&frame).is_empty(), "alpha 0 painted vertices");
    }

    #[test]
    fn a_polygon_is_placed_by_its_bounding_box_like_a_dot() {
        let shape = ScreenShape {
            anchor: Anchor::BottomRight,
            offset: [-50.0, -30.0],
            ..panel(cut_corner(), CYAN, None)
        };

        let frame = frame_of(&[shape], [800.0, 600.0], 1.0);

        let (min, max) = bounds(&vertices(&frame));
        // The box's bottom right corner at the screen's, less the offset, within the fill's
        // one pixel feather.
        assert!(
            (max[0] - 750.0).abs() <= 1.0 && (max[1] - 570.0).abs() <= 1.0,
            "{min:?} {max:?}"
        );
        assert!(
            (min[0] - 650.0).abs() <= 1.0 && (min[1] - 470.0).abs() <= 1.0,
            "{min:?} {max:?}"
        );
    }
}

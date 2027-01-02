//! Scatter: small repeated pieces placed over level surfaces from rules the game supplies.
//!
//! A [`ScatterRule`] names a surface material, a density, weighted pieces, a size range and
//! the steepest slope it places on. A [`ScatterField`]
//! indexes surfaces by ground cell and places each cell's pieces as a pure function of the
//! seed, the rule, the surface, the triangle and the cell, so a cell can be placed alone,
//! in any order, and gives the same pieces every time on a build. Each instance draws its
//! position, yaw, rank, piece and scale from its own stream, in that order. Pieces placed at
//! run time (`none` rules) are presentation: they never reach the sim, a save or a replay. Only
//! the baked gameplay pieces of [`bake`] are stored, beside the level, and pinned by its hash.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use glam::{Affine3A, Quat, Vec3};
use moho_render_api::WorldMesh;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub mod bake;
pub mod hand;
mod overhead;
pub mod solids;

/// The most pieces per m² a rule may ask for.
pub const MAX_DENSITY: f32 = 100.0;

/// Side of a placement cell on the ground plane, in metres.
pub const SCATTER_CELL_METRES: f32 = 16.0;

/// Pieces land only within this distance of the origin on X and Z, which bounds the cells one
/// triangle can span; the part of a triangle beyond it is cut off.
pub(super) const MAX_COORDINATE: f32 = 8_192.0;

/// The largest `density_scale` a field applies; a larger one is treated as this, which keeps
/// a rule's density at or under `MAX_DENSITY * MAX_DENSITY_SCALE` pieces per m².
pub const MAX_DENSITY_SCALE: f32 = 8.0;

/// Clipped polygons smaller than this (m²) are rounding noise at a cell border.
const MIN_POLYGON_AREA: f64 = 1e-6;

/// Triangles whose normal is within this many degrees of horizontal place nothing: their
/// ground footprint is a sliver and clipping them on the XZ plane degenerates.
const STEEPEST_DEGREES: f64 = 1.0;

/// A cell's square (m²) with 1% to spare. A clipped polygon lies in one cell, so its area is
/// at most this over its triangle's upness; only a degenerate polygon reaches that cap.
const CELL_AREA_WITH_SLACK: f64 = (SCATTER_CELL_METRES * SCATTER_CELL_METRES) as f64 * 1.01;

/// What a scatter piece does to the sim; only `None` is placed at run time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Interaction {
    /// Cosmetic: placed at run time and never seen by the sim.
    #[default]
    None,
    /// Blocks movement, shots and sight; baked into the level, never placed here.
    Solid,
    /// Slows movement and blocks sight; baked into the level, never placed here.
    Soft,
    /// A physical prop; baked into the level, never placed here.
    Loose,
}

/// One piece a rule places.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterPiece {
    /// Model path the game resolves.
    pub model: String,
    /// Relative share of the rule's pieces this one takes; finite and above 0.
    #[serde(default = "default_weight")]
    pub weight: f32,
}

fn default_weight() -> f32 {
    1.0
}

/// Why a rule was refused.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum ScatterRuleError {
    /// The density is not finite or not in `(0, MAX_DENSITY]`.
    #[error("density {0} must be finite and in (0, 100]")]
    BadDensity(f32),
    /// The rule lists no piece.
    #[error("a rule needs at least one piece")]
    NoPieces,
    /// The rule lists more pieces than a `u16` piece index can name.
    #[error("a rule may list at most 65536 pieces, found {0}")]
    TooManyPieces(usize),
    /// A piece weight is not finite or not above 0.
    #[error("piece weight {0} must be finite and above 0")]
    BadWeight(f32),
    /// The size range is not finite, not `0 < min <= max <= 100`.
    #[error("size [{}, {}] must be finite with 0 < min <= max <= 100", .0[0], .0[1])]
    BadSize([f32; 2]),
    /// The slope limit is not finite or not in `0..=90` degrees.
    #[error("max_slope {0} must be finite and in 0..=90 degrees")]
    BadSlope(f32),
}

/// The largest size a rule's scale range may reach.
const MAX_SIZE: f32 = 100.0;

/// The steepest slope limit, which places on every surface.
const MAX_SLOPE_DEGREES: f32 = 90.0;

/// A slope test's tolerance on the normal's up component, so a surface exactly at the limit
/// keeps its pieces despite rounding.
const SLOPE_TOLERANCE: f64 = 1e-4;

/// The scale range of a rule that names none: every piece at its model's own size.
const UNIT_SIZE: [f32; 2] = [1.0, 1.0];

fn default_max_slope() -> f32 {
    MAX_SLOPE_DEGREES
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRule {
    material: String,
    density: f32,
    pieces: Vec<ScatterPiece>,
    size: Option<[f32; 2]>,
    #[serde(default = "default_max_slope")]
    max_slope: f32,
    #[serde(default)]
    interaction: Interaction,
}

/// A scatter rule: which material, how dense, which pieces by weight, which size range and
/// how steep a surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawRule")]
pub struct ScatterRule {
    material: String,
    density: f32,
    pieces: Vec<ScatterPiece>,
    size: [f32; 2],
    max_slope: f32,
    interaction: Interaction,
}

impl TryFrom<RawRule> for ScatterRule {
    type Error = ScatterRuleError;

    fn try_from(raw: RawRule) -> Result<Self, Self::Error> {
        if !(raw.density.is_finite() && raw.density > 0.0 && raw.density <= MAX_DENSITY) {
            return Err(ScatterRuleError::BadDensity(raw.density));
        }
        if raw.pieces.is_empty() {
            return Err(ScatterRuleError::NoPieces);
        }
        if raw.pieces.len() > usize::from(u16::MAX) + 1 {
            return Err(ScatterRuleError::TooManyPieces(raw.pieces.len()));
        }
        if let Some(piece) = raw
            .pieces
            .iter()
            .find(|piece| !(piece.weight.is_finite() && piece.weight > 0.0))
        {
            return Err(ScatterRuleError::BadWeight(piece.weight));
        }
        let size = raw.size.unwrap_or(UNIT_SIZE);
        let [min, max] = size;
        if !(min.is_finite() && max.is_finite() && min > 0.0 && min <= max && max <= MAX_SIZE) {
            return Err(ScatterRuleError::BadSize(size));
        }
        if !(raw.max_slope.is_finite() && (0.0..=MAX_SLOPE_DEGREES).contains(&raw.max_slope)) {
            return Err(ScatterRuleError::BadSlope(raw.max_slope));
        }
        Ok(Self {
            material: raw.material,
            density: raw.density,
            pieces: raw.pieces,
            size,
            max_slope: raw.max_slope,
            interaction: raw.interaction,
        })
    }
}

impl ScatterRule {
    /// The surface material the rule places pieces on.
    pub fn material(&self) -> &str {
        &self.material
    }

    /// Pieces per m² of surface at the default detail; finite and in `(0, MAX_DENSITY]`.
    pub fn density(&self) -> f32 {
        self.density
    }

    /// The pieces the rule places, chosen per instance by weight; at least one, at most 65 536.
    pub fn pieces(&self) -> &[ScatterPiece] {
        &self.pieces
    }

    /// The uniform scale range each placed piece draws from: `0 < min <= max <= 100`,
    /// default `1.0..=1.0`.
    pub fn size(&self) -> std::ops::RangeInclusive<f32> {
        self.size[0]..=self.size[1]
    }

    /// The steepest surface, in degrees from horizontal, the rule places on; in `0..=90`,
    /// inclusive, default 90.
    pub fn max_slope_degrees(&self) -> f32 {
        self.max_slope
    }

    /// What the placed pieces do to the sim.
    pub fn interaction(&self) -> Interaction {
        self.interaction
    }
}

/// A cell of the ground grid: `floor(x / 16)`, `floor(z / 16)`. A cell covers
/// `[16 * x, 16 * (x + 1))` on X and likewise on Z.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CellCoord {
    pub x: i32,
    pub z: i32,
}

/// A level surface scatter can land on.
pub struct ScatterSurface<'a> {
    /// Names the surface in the placement streams; unique per surface of one field.
    pub key: u32,
    pub mesh: &'a WorldMesh,
    /// The material name rules match against.
    pub material: &'a str,
}

/// One placed piece.
#[derive(Copy, Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScatterInstance {
    pub position: Vec3,
    /// Rotation about +Y in radians, in `[0, TAU)`.
    pub yaw: f32,
    pub scale: f32,
    /// Uniform in `[0, 1)`; a thinner preset drops the highest ranks first.
    pub rank: f32,
}

impl ScatterInstance {
    /// Scale, then yaw about +Y, then translate.
    pub fn transform(&self) -> Affine3A {
        Affine3A::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            Quat::from_rotation_y(self.yaw),
            self.position,
        )
    }
}

/// Every instance of one piece of one rule.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceSet {
    pub rule: String,
    /// Index into the rule's pieces; below 65 536.
    pub piece: usize,
    pub instances: Vec<ScatterInstance>,
}

/// Rules and surfaces indexed by cell; places pieces per cell.
///
/// Pieces placed at run time are presentation, never saved: neither [`PieceSet`] nor
/// [`ScatterInstance`] implements `Serialize`. The gameplay pieces a bake stores are
/// [`bake::BakedPiece`]s.
///
/// ```
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<String>();
/// let _ = std::any::type_name::<moho_level::PieceSet>();
/// let _ = std::any::type_name::<moho_level::ScatterInstance>();
/// ```
///
/// ```compile_fail
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<moho_level::PieceSet>();
/// ```
///
/// ```compile_fail
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<moho_level::ScatterInstance>();
/// ```
pub struct ScatterField {
    seed: u64,
    /// The density multiplier, in `0..=MAX_DENSITY_SCALE`; zero when the caller's was zero,
    /// negative or NaN.
    scale: f64,
    /// Rules that place, ascending by id.
    rules: Vec<ActiveRule>,
    /// Ids of the rules that are never placed here, ascending.
    skipped: Vec<String>,
    cells: BTreeMap<CellCoord, Vec<Patch>>,
    skipped_triangles: usize,
    /// The solids the placed pieces are kept clear of, once asked for.
    overhead: Option<overhead::Overhead>,
}

struct ActiveRule {
    id: String,
    id_hash: u64,
    material: String,
    density: f32,
    /// The running total of the pieces' weights, so a draw in `[0, total)` picks a piece.
    cumulative_weights: Vec<f64>,
    size: [f32; 2],
    /// `cos(max_slope)`, less the tolerance: the least `|n.y|` a triangle may have.
    least_upness: f64,
}

impl ActiveRule {
    fn of(id: &str, rule: &ScatterRule) -> Self {
        let mut total = 0.0;
        let cumulative_weights = rule
            .pieces()
            .iter()
            .map(|piece| {
                total += f64::from(piece.weight);
                total
            })
            .collect();
        Self {
            id: id.to_owned(),
            id_hash: fnv1a(id),
            material: rule.material().to_owned(),
            density: rule.density(),
            cumulative_weights,
            size: [*rule.size().start(), *rule.size().end()],
            least_upness: f64::from(rule.max_slope_degrees()).to_radians().cos() - SLOPE_TOLERANCE,
        }
    }

    /// The piece a draw `u` in `[0, 1)` picks: pieces own stretches of `[0, 1)` as long as
    /// their share of the total weight.
    fn choose_piece(&self, u: f32) -> usize {
        let last = self.cumulative_weights.len() - 1;
        let target = f64::from(u) * self.cumulative_weights[last];
        self.cumulative_weights
            .partition_point(|&upto| upto <= target)
            .min(last)
    }
}

/// One triangle of one surface clipped to one cell, for one rule.
struct Patch {
    rule: usize,
    surface: u32,
    triangle: u32,
    polygon: Vec<Vec3>,
    /// The most area (m²) the polygon's pieces are counted over; see [`patch_area_cap`].
    max_area: f64,
}

impl ScatterField {
    /// Builds the cell index; places nothing yet. `density_scale` multiplies every rule's
    /// density, up to [`MAX_DENSITY_SCALE`], which a larger scale, +∞ included, counts as;
    /// zero, negative or NaN places nothing.
    ///
    /// Only rules with [`Interaction::None`] are placed; the others are listed by
    /// [`skipped_rules`](Self::skipped_rules). Triangles that are not finite, have no area,
    /// lie within a degree of vertical or lie wholly beyond 8 192 m from the origin on X or Z
    /// place nothing. The part of any other triangle beyond 8 192 m is cut off and places
    /// nothing. [`skipped_triangles`](Self::skipped_triangles) counts both kinds. A rule
    /// places nothing on a triangle steeper than its `max_slope`, judged per triangle.
    pub fn new<'a>(
        surfaces: impl IntoIterator<Item = ScatterSurface<'a>>,
        rules: impl IntoIterator<Item = (&'a str, &'a ScatterRule)>,
        seed: u64,
        density_scale: f32,
    ) -> Self {
        Self::build(surfaces, rules, seed, density_scale, false)
    }

    /// The field a bake places: [`new`](Self::new) with the interaction filter inverted. Only
    /// rules that are not [`Interaction::None`] are placed, at density scale 1; the cosmetic
    /// rules are listed by [`skipped_rules`](Self::skipped_rules).
    pub fn for_bake<'a>(
        surfaces: impl IntoIterator<Item = ScatterSurface<'a>>,
        rules: impl IntoIterator<Item = (&'a str, &'a ScatterRule)>,
        seed: u64,
    ) -> Self {
        Self::build(surfaces, rules, seed, 1.0, true)
    }

    /// Leaves out every piece that one of `solids` would cut; moves no other piece.
    ///
    /// A piece is cut when a solid triangle, either side, crosses the vertical line up from
    /// its foot lower than `height_of(rule id, piece index)` times the piece's scale; a point
    /// on a triangle's edge is on it. `height_of` gives metres above the model's origin at
    /// scale 1. A triangle within 5 mm of the foot, measured square to it, is the ground the
    /// piece stands on and cuts nothing, so `solids` may include the ground itself. The
    /// width of a piece is not considered.
    ///
    /// Only what [`place_cell`](Self::place_cell) and [`place_all`](Self::place_all) return
    /// changes; a field from [`for_bake`](Self::for_bake) is not meant for this.
    #[must_use]
    pub fn kept_clear_of<'a>(
        mut self,
        solids: impl IntoIterator<Item = &'a WorldMesh>,
        height_of: impl Fn(&str, usize) -> f32,
    ) -> Self {
        let heights = self
            .rules
            .iter()
            .map(|rule| {
                (0..rule.cumulative_weights.len())
                    .map(|piece| height_of(&rule.id, piece))
                    .collect()
            })
            .collect();
        let holds_pieces = |cell| self.cells.contains_key(&cell);
        self.overhead = Some(overhead::Overhead::new(solids, holds_pieces, heights));
        self
    }

    /// Places the rules whose interaction is not `None` when `gameplay`, else those whose is.
    fn build<'a>(
        surfaces: impl IntoIterator<Item = ScatterSurface<'a>>,
        rules: impl IntoIterator<Item = (&'a str, &'a ScatterRule)>,
        seed: u64,
        density_scale: f32,
        gameplay: bool,
    ) -> Self {
        let by_id: BTreeMap<&str, &ScatterRule> = rules.into_iter().collect();
        let mut active = Vec::new();
        let mut skipped = Vec::new();
        for (id, rule) in by_id {
            if (rule.interaction() != Interaction::None) == gameplay {
                active.push(ActiveRule::of(id, rule));
            } else {
                skipped.push(id.to_owned());
            }
        }

        let mut cells: BTreeMap<CellCoord, Vec<Patch>> = BTreeMap::new();
        let mut skipped_triangles = 0;
        for surface in surfaces {
            let matching: Vec<usize> = active
                .iter()
                .enumerate()
                .filter(|(_, rule)| rule.material == surface.material)
                .map(|(index, _)| index)
                .collect();
            if matching.is_empty() {
                continue;
            }
            let positions = surface.mesh.positions();
            for (triangle, corners) in surface.mesh.indices().as_chunks::<3>().0.iter().enumerate()
            {
                let corner = |i: usize| Vec3::from(positions[corners[i] as usize]);
                let corners = [corner(0), corner(1), corner(2)];
                let Some(upness) = placeable_upness(&corners) else {
                    skipped_triangles += 1;
                    continue;
                };
                let climbable: Vec<usize> = matching
                    .iter()
                    .copied()
                    .filter(|&rule| upness >= active[rule].least_upness)
                    .collect();
                if climbable.is_empty() {
                    continue;
                }
                if reaches_past_range(&corners) {
                    skipped_triangles += 1;
                }
                index_triangle(
                    &mut cells,
                    &corners,
                    patch_area_cap(upness),
                    (surface.key, triangle as u32),
                    &climbable,
                );
            }
        }
        for patches in cells.values_mut() {
            patches.sort_by_key(|patch| (patch.rule, patch.surface, patch.triangle));
        }

        // `f32::min` returns the other operand for NaN, so the sign check comes first.
        let scale = if density_scale > 0.0 {
            f64::from(density_scale.min(MAX_DENSITY_SCALE))
        } else {
            0.0
        };
        Self {
            seed,
            scale,
            rules: active,
            skipped,
            cells,
            skipped_triangles,
            overhead: None,
        }
    }

    /// Cells holding a triangle of a surface a placed rule matches, ascending.
    pub fn cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        self.cells.keys().copied()
    }

    /// The axis-aligned box of the matching surfaces' polygons clipped to `cell`, for
    /// culling; `None` when the cell holds none.
    pub fn cell_bounds(&self, cell: CellCoord) -> Option<(Vec3, Vec3)> {
        let patches = self.cells.get(&cell)?;
        let points = patches
            .iter()
            .flat_map(|patch| patch.polygon.iter().copied());
        points.fold(None, |bounds, point| match bounds {
            None => Some((point, point)),
            Some((min, max)) => Some((min.min(point), max.max(point))),
        })
    }

    /// The pieces of one cell, by rule id then piece index; sets without instances are
    /// left out. Pure: the same field and cell give the same result.
    pub fn place_cell(&self, cell: CellCoord) -> Vec<PieceSet> {
        let mut merged = BTreeMap::new();
        self.place_into(cell, &mut merged);
        self.sets_of(merged)
    }

    /// Every cell's pieces, merged per rule and piece. For tests and tools; a game places
    /// the cells it needs.
    pub fn place_all(&self) -> Vec<PieceSet> {
        let mut merged = BTreeMap::new();
        for &cell in self.cells.keys() {
            self.place_into(cell, &mut merged);
        }
        self.sets_of(merged)
    }

    /// Ids of the rules this field does not place, ascending: the cosmetic rules for a field
    /// from [`ScatterField::for_bake`], the gameplay rules otherwise (for the game to warn
    /// about).
    pub fn skipped_rules(&self) -> impl Iterator<Item = &str> + '_ {
        self.skipped.iter().map(String::as_str)
    }

    /// How many triangles of matching surfaces place less than their whole area: nothing, for
    /// being not finite, without area, within a degree of vertical or wholly past the
    /// placement range on X or on Z, or only their part inside the range. Those that place
    /// nothing are judged before any rule's slope. A triangle that passes them but is steeper
    /// than every matching rule's `max_slope` is not counted, even when part of it lies past
    /// the range.
    pub fn skipped_triangles(&self) -> usize {
        self.skipped_triangles
    }

    fn place_into(&self, cell: CellCoord, merged: &mut Merged) {
        let Some(patches) = self.cells.get(&cell) else {
            return;
        };
        let columns = self
            .overhead
            .as_ref()
            .and_then(|overhead| overhead.columns(cell));
        let mut placed = Vec::new();
        for patch in patches {
            self.place_patch(cell, patch, &mut placed);
            for (piece, instance) in placed.drain(..) {
                let cut = columns.as_ref().is_some_and(|columns| {
                    columns.cuts(patch.rule, piece, instance.position, instance.scale)
                });
                if cut {
                    continue;
                }
                merged
                    .entry((patch.rule, piece))
                    .or_default()
                    .push(instance);
            }
        }
    }

    fn sets_of(&self, merged: Merged) -> Vec<PieceSet> {
        merged
            .into_iter()
            .map(|((rule, piece), instances)| PieceSet {
                rule: self.rules[rule].id.clone(),
                piece,
                instances,
            })
            .collect()
    }

    /// Appends the patch's instances, each with the index of its piece.
    fn place_patch(&self, cell: CellCoord, patch: &Patch, out: &mut Vec<(usize, ScatterInstance)>) {
        let rule = &self.rules[patch.rule];
        let fans = Fans::of(&patch.polygon);
        let expected = fans.total.min(patch.max_area) * f64::from(rule.density) * self.scale;
        let key = [
            rule.id_hash,
            u64::from(patch.surface),
            u64::from(patch.triangle),
            u64::from(cell.x as u32),
            u64::from(cell.z as u32),
        ]
        .into_iter()
        .fold(mix64(self.seed), fold_key);

        let whole = expected.floor();
        let rounds_up = f64::from(Stream::new(key).next_f32()) < expected - whole;
        let count = whole as usize + usize::from(rounds_up);
        for index in 0..count {
            let mut stream = Stream::new(fold_key(key, index as u64 + 1));
            let position = clamp_to_cell(fans.point(&patch.polygon, &mut stream), cell);
            let yaw = (stream.next_f32() * TAU).min(TAU.next_down());
            let rank = stream.next_f32();
            let piece = rule.choose_piece(stream.next_f32());
            let scale = scale_between(rule.size, stream.next_f32());
            out.push((
                piece,
                ScatterInstance {
                    position,
                    yaw,
                    scale,
                    rank,
                },
            ));
        }
    }
}

/// The scale a draw `u` in `[0, 1)` gives in `[min, max]`.
fn scale_between([min, max]: [f32; 2], u: f32) -> f32 {
    min + u * (max - min)
}

/// Placed instances by rule index and piece index.
type Merged = BTreeMap<(usize, usize), Vec<ScatterInstance>>;

/// The triangles a convex polygon fans into from its first vertex, with their areas.
struct Fans {
    areas: Vec<f64>,
    total: f64,
}

impl Fans {
    fn of(polygon: &[Vec3]) -> Self {
        let areas: Vec<f64> = (1..polygon.len() - 1)
            .map(|i| triangle_area(polygon[0], polygon[i], polygon[i + 1]))
            .collect();
        let total = areas.iter().sum();
        Self { areas, total }
    }

    /// A point uniform over the polygon: a fan triangle chosen by area, then a uniform
    /// barycentric point in it. Draws three numbers.
    fn point(&self, polygon: &[Vec3], stream: &mut Stream) -> Vec3 {
        let target = f64::from(stream.next_f32()) * self.total;
        let mut passed = 0.0;
        let mut chosen = self.areas.len() - 1;
        for (index, area) in self.areas.iter().enumerate() {
            passed += area;
            if target < passed {
                chosen = index;
                break;
            }
        }
        let root = stream.next_f32().sqrt();
        let along = stream.next_f32();
        let (b, c) = (root * (1.0 - along), root * along);
        polygon[0] * (1.0 - root) + polygon[chosen + 1] * b + polygon[chosen + 2] * c
    }
}

fn triangle_area(a: Vec3, b: Vec3, c: Vec3) -> f64 {
    f64::from((b - a).cross(c - a).length()) * 0.5
}

/// Keeps `position` inside `cell`'s half-open square; rounding in the interpolation can
/// land a point on the border it was clipped to.
fn clamp_to_cell(position: Vec3, cell: CellCoord) -> Vec3 {
    let along = |value: f32, index: i32| {
        let low = index as f32 * SCATTER_CELL_METRES;
        let high = ((index + 1) as f32).next_down() * SCATTER_CELL_METRES;
        value.clamp(low, high)
    };
    Vec3::new(
        along(position.x, cell.x),
        position.y,
        along(position.z, cell.z),
    )
}

/// How upright a triangle faces, `|n.y| / |n|`, when it can take pieces: finite, reaching
/// into the placement range, with area and not within a degree of vertical.
fn placeable_upness(corners: &[Vec3; 3]) -> Option<f64> {
    if !corners.iter().all(|v| v.is_finite()) {
        return None;
    }
    let (min, max) = bounds(corners);
    if min.x > MAX_COORDINATE
        || max.x < -MAX_COORDINATE
        || min.z > MAX_COORDINATE
        || max.z < -MAX_COORDINATE
    {
        return None;
    }
    let [a, b, c] = corners.map(Vec3::as_dvec3);
    let normal = (b - a).cross(c - a);
    let length = normal.length();
    let upness = normal.y.abs() / length;
    // A zero-length normal divides to NaN, which fails the comparison.
    (length.is_finite() && upness >= STEEPEST_DEGREES.to_radians().sin()).then_some(upness)
}

/// Whether part of the triangle lies beyond the placement range on X or Z.
fn reaches_past_range(corners: &[Vec3; 3]) -> bool {
    let (min, max) = bounds(corners);
    min.x < -MAX_COORDINATE
        || max.x > MAX_COORDINATE
        || min.z < -MAX_COORDINATE
        || max.z > MAX_COORDINATE
}

/// The most area a patch of a triangle with this upness can have: a cell's square tilted to
/// the triangle's slope, with slack. Caps a degenerate clip's pieces at what a whole cell of
/// that slope would get.
fn patch_area_cap(upness: f64) -> f64 {
    CELL_AREA_WITH_SLACK / upness
}

/// Clips the triangle to every cell it may overlap and records the non-empty pieces for
/// each of `rules`. Each column of cells is clipped once, and only the rows that column's
/// strip spans are visited, so a long thin triangle costs the cells it crosses, not its box.
fn index_triangle(
    cells: &mut BTreeMap<CellCoord, Vec<Patch>>,
    corners: &[Vec3; 3],
    max_area: f64,
    (surface, triangle): (u32, u32),
    rules: &[usize],
) {
    let (min, max) = bounds(corners);
    for x in cell_span(min.x, max.x) {
        let Some(strip) = clip_to_column(corners, x) else {
            continue;
        };
        let (low_z, high_z) = z_extent(&strip);
        // A strip lies inside its triangle, so the triangle's own rows also bound it.
        for z in cell_span(low_z.max(min.z), high_z.min(max.z)) {
            let cell = CellCoord { x, z };
            let Some(polygon) = clip_to_row(strip.clone(), z) else {
                continue;
            };
            let patches = cells.entry(cell).or_default();
            let patch = |rule, polygon| Patch {
                rule,
                surface,
                triangle,
                polygon,
                max_area,
            };
            if let Some((&last_rule, earlier)) = rules.split_last() {
                patches.extend(earlier.iter().map(|&rule| patch(rule, polygon.clone())));
                patches.push(patch(last_rule, polygon));
            }
        }
    }
}

/// The first and last cell of the placement range on one axis.
const FIRST_CELL: i32 = -((MAX_COORDINATE / SCATTER_CELL_METRES) as i32);
const LAST_CELL: i32 = (MAX_COORDINATE / SCATTER_CELL_METRES) as i32 - 1;

/// The cells from `low` to `high` on one axis, kept inside the placement range.
fn cell_span(low: f32, high: f32) -> std::ops::RangeInclusive<i32> {
    cell_index(low).max(FIRST_CELL)..=cell_index(high).min(LAST_CELL)
}

/// The index of the cell a coordinate falls in on one axis: `floor(value / 16)`.
pub(super) fn cell_index(value: f32) -> i32 {
    (value / SCATTER_CELL_METRES).floor() as i32
}

/// The axis-aligned box around a triangle's corners.
fn bounds(corners: &[Vec3; 3]) -> (Vec3, Vec3) {
    (
        corners[0].min(corners[1]).min(corners[2]),
        corners[0].max(corners[1]).max(corners[2]),
    )
}

/// The lowest and highest Z of a polygon's vertices.
fn z_extent(polygon: &[Vec3]) -> (f32, f32) {
    polygon
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), point| {
            (low.min(point.z), high.max(point.z))
        })
}

/// The triangle clipped to the X edges of column `x`'s cells (Sutherland-Hodgman); clipped
/// vertices stay on the triangle's plane. `None` when nothing is left.
fn clip_to_column(corners: &[Vec3; 3], x: i32) -> Option<Vec<Vec3>> {
    let low = x as f32 * SCATTER_CELL_METRES;
    clip_between(corners.to_vec(), 0, low, low + SCATTER_CELL_METRES)
}

/// A column strip clipped to the Z edges of row `z`'s cell; `None` when too small to place
/// on.
fn clip_to_row(strip: Vec<Vec3>, z: i32) -> Option<Vec<Vec3>> {
    let low = z as f32 * SCATTER_CELL_METRES;
    let polygon = clip_between(strip, 2, low, low + SCATTER_CELL_METRES)?;
    (Fans::of(&polygon).total >= MIN_POLYGON_AREA).then_some(polygon)
}

/// The polygon clipped to `low <= axis <= high`; `None` when fewer than three vertices are
/// left after either edge.
fn clip_between(polygon: Vec<Vec3>, axis: usize, low: f32, high: f32) -> Option<Vec<Vec3>> {
    let mut polygon = polygon;
    let mut scratch = Vec::with_capacity(8);
    for (bound, keep_above) in [(low, true), (high, false)] {
        clip_edge(&polygon, &mut scratch, axis, bound, keep_above);
        std::mem::swap(&mut polygon, &mut scratch);
        if polygon.len() < 3 {
            return None;
        }
    }
    Some(polygon)
}

/// Keeps the part of `input` on one side of `axis = bound`, into `output`.
fn clip_edge(input: &[Vec3], output: &mut Vec<Vec3>, axis: usize, bound: f32, keep_above: bool) {
    let inside = |p: Vec3| {
        if keep_above {
            p[axis] >= bound
        } else {
            p[axis] <= bound
        }
    };
    output.clear();
    for (index, &current) in input.iter().enumerate() {
        let next = input[(index + 1) % input.len()];
        match (inside(current), inside(next)) {
            (true, true) => output.push(next),
            (true, false) => output.push(crossing(current, next, axis, bound)),
            (false, true) => {
                output.push(crossing(current, next, axis, bound));
                output.push(next);
            }
            (false, false) => {}
        }
    }
}

/// Where the edge `a` to `b` meets `axis = bound`.
fn crossing(a: Vec3, b: Vec3, axis: usize, bound: f32) -> Vec3 {
    let t = (bound - a[axis]) / (b[axis] - a[axis]);
    let mut point = a + (b - a) * t;
    point[axis] = bound;
    point
}

/// SplitMix64's increment: `2^64 / phi`, rounded to odd.
const GAMMA: u64 = 0x9e37_79b9_7f4a_7c15;

/// SplitMix64's output finalizer; a bijection on `u64`.
const fn mix64(x: u64) -> u64 {
    let z = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Mixes one more part into a stream key.
fn fold_key(key: u64, part: u64) -> u64 {
    mix64(key ^ mix64(part))
}

/// The 64-bit FNV-1a hash of `name`.
fn fnv1a(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// A SplitMix64 generator, local to scatter: placement is presentation, not sim randomness.
struct Stream {
    state: u64,
}

impl Stream {
    fn new(key: u64) -> Self {
        Self { state: mix64(key) }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GAMMA);
        mix64(self.state)
    }

    /// The next value in `[0, 1)`, the top 24 bits times `2^-24`.
    fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16_777_216.0
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod rule_tests;

#[cfg(test)]
mod density_scale_tests;

#[cfg(test)]
mod overhead_tests;

//! The solids a field keeps clear of: their triangles listed per placement cell, then sorted
//! into columns of one metre when a cell is placed, so a piece checks only the triangles
//! over its own column.

use std::collections::BTreeMap;

use glam::{DVec3, Vec3};
use moho_render_api::WorldMesh;

use super::{CellCoord, SCATTER_CELL_METRES, bounds, cell_span, placeable_upness};

/// A solid within this many metres of a piece's foot, measured square to the solid, is the
/// ground the piece stands on and never cuts it.
const GROUND_METRES: f64 = 0.005;

/// How far outside a triangle's edge a point still counts as on it, so a piece on the seam
/// between two triangles is inside at least one despite rounding.
const EDGE_SLACK_METRES: f64 = 1e-6;

/// Columns of one metre on a side in a cell.
const COLUMNS_PER_SIDE: usize = SCATTER_CELL_METRES as usize;

type Triangle = [Vec3; 3];

/// The solids' triangles by cell, and each rule's piece heights.
pub(super) struct Overhead {
    cells: BTreeMap<CellCoord, Vec<Triangle>>,
    /// By rule index, then piece index: metres above the origin at scale 1.
    heights: Vec<Vec<f32>>,
}

impl Overhead {
    /// Lists every placeable triangle of `solids` under each cell its box touches for which
    /// `holds_pieces` is true.
    pub(super) fn new<'a>(
        solids: impl IntoIterator<Item = &'a WorldMesh>,
        holds_pieces: impl Fn(CellCoord) -> bool,
        heights: Vec<Vec<f32>>,
    ) -> Self {
        let mut cells: BTreeMap<CellCoord, Vec<Triangle>> = BTreeMap::new();
        for solid in solids {
            let positions = solid.positions();
            for corners in solid.indices().as_chunks::<3>().0 {
                let triangle = corners.map(|i| Vec3::from(positions[i as usize]));
                if placeable_upness(&triangle).is_none() {
                    continue;
                }
                let (min, max) = bounds(&triangle);
                for x in cell_span(min.x, max.x) {
                    for z in cell_span(min.z, max.z) {
                        let cell = CellCoord { x, z };
                        if holds_pieces(cell) {
                            cells.entry(cell).or_default().push(triangle);
                        }
                    }
                }
            }
        }
        Self { cells, heights }
    }

    /// The triangles over `cell` sorted into columns; `None` when none lies over it.
    pub(super) fn columns(&self, cell: CellCoord) -> Option<Columns<'_>> {
        let triangles = self.cells.get(&cell)?;
        let origin = (
            cell.x as f32 * SCATTER_CELL_METRES,
            cell.z as f32 * SCATTER_CELL_METRES,
        );
        let mut lists = vec![Vec::new(); COLUMNS_PER_SIDE * COLUMNS_PER_SIDE];
        for (index, triangle) in triangles.iter().enumerate() {
            let (min, max) = bounds(triangle);
            for column_z in column_of(min.z, origin.1)..=column_of(max.z, origin.1) {
                for column_x in column_of(min.x, origin.0)..=column_of(max.x, origin.0) {
                    lists[column_z * COLUMNS_PER_SIDE + column_x].push(index);
                }
            }
        }
        Some(Columns {
            triangles,
            lists,
            origin,
            heights: &self.heights,
        })
    }
}

/// The column of one metre a coordinate falls in, kept inside the cell.
fn column_of(value: f32, origin: f32) -> usize {
    ((value - origin).floor().max(0.0) as usize).min(COLUMNS_PER_SIDE - 1)
}

/// One cell's solid triangles sorted into 16 x 16 columns.
pub(super) struct Columns<'a> {
    triangles: &'a [Triangle],
    lists: Vec<Vec<usize>>,
    origin: (f32, f32),
    heights: &'a [Vec<f32>],
}

impl Columns<'_> {
    /// Whether a solid triangle crosses the vertical line up from `foot` lower than the
    /// height of piece `piece` of rule `rule` at `scale`. Either side of a triangle cuts; a
    /// point on an edge is inside; a triangle within [`GROUND_METRES`] of the foot is the
    /// ground and never cuts.
    pub(super) fn cuts(&self, rule: usize, piece: usize, foot: Vec3, scale: f32) -> bool {
        let reach = f64::from(self.heights[rule][piece] * scale);
        let column =
            column_of(foot.z, self.origin.1) * COLUMNS_PER_SIDE + column_of(foot.x, self.origin.0);
        let foot = foot.as_dvec3();
        self.lists[column].iter().any(|&index| {
            crossing_rise(&self.triangles[index], foot).is_some_and(|rise| rise < reach)
        })
    }
}

/// How far above `foot` the triangle crosses the vertical line through it, when it does so
/// above the foot and is not the ground under it.
fn crossing_rise(triangle: &Triangle, foot: DVec3) -> Option<f64> {
    let [a, b, c] = triangle.map(Vec3::as_dvec3);
    let inside = [(a, b), (b, c), (c, a)].iter().all(|&(from, to)| {
        let side = (to.x - from.x) * (foot.z - from.z) - (to.z - from.z) * (foot.x - from.x);
        side >= -EDGE_SLACK_METRES * (to.x - from.x).hypot(to.z - from.z)
    }) || [(a, b), (b, c), (c, a)].iter().all(|&(from, to)| {
        let side = (to.x - from.x) * (foot.z - from.z) - (to.z - from.z) * (foot.x - from.x);
        side <= EDGE_SLACK_METRES * (to.x - from.x).hypot(to.z - from.z)
    });
    if !inside {
        return None;
    }
    let normal = (b - a).cross(c - a);
    let height = a.y - (normal.x * (foot.x - a.x) + normal.z * (foot.z - a.z)) / normal.y;
    let rise = height - foot.y;
    let square_to_the_solid = rise.abs() * normal.y.abs() / normal.length();
    (rise > 0.0 && square_to_the_solid > GROUND_METRES).then_some(rise)
}

//! Which scatter cells to build, free and draw: pure choices from the eye, the frustum and
//! each cell's box.

use glam::{Vec3, Vec4};
use moho_level::{CellCoord, SCATTER_CELL_METRES};

use super::ScatterDetail;

/// An axis-aligned box as `(min, max)`.
pub(crate) type Bounds = (Vec3, Vec3);

/// Builds per frame once the field is first drawn; scoping in raises it.
pub(crate) const MAX_CELL_BUILDS_PER_FRAME: usize = 4;

/// Builds per frame while the zoom rises, so a scope reaches its far cells as it opens.
pub(crate) const SCOPING_IN_CELL_BUILDS_PER_FRAME: usize = 16;

/// The cells of the ground grid whose square lies within `reach` metres of `eye` on X and Z.
pub(crate) fn cells_within(eye: Vec3, reach: f32) -> Vec<CellCoord> {
    let cell_of = |value: f32| value.div_euclid(SCATTER_CELL_METRES) as i32;
    let xs = cell_of(eye.x - reach)..=cell_of(eye.x + reach);
    let zs = cell_of(eye.z - reach)..=cell_of(eye.z + reach);
    xs.flat_map(|x| zs.clone().map(move |z| CellCoord { x, z }))
        .collect()
}

/// Whether the box, grown by `grow`, is within `end` metres of `eye`: a cell to build.
pub(crate) fn in_reach(eye: Vec3, bounds: Bounds, grow: f32, end: f32) -> bool {
    distance_to(eye, grown(bounds, grow)) <= end
}

/// Whether a built cell is far enough past `end` to free: more than one cell past it.
pub(crate) fn should_free(eye: Vec3, bounds: Bounds, grow: f32, end: f32) -> bool {
    distance_to(eye, grown(bounds, grow)) > end + SCATTER_CELL_METRES
}

fn grown((min, max): Bounds, grow: f32) -> Bounds {
    (min - Vec3::splat(grow), max + Vec3::splat(grow))
}

/// Distance from `eye` to the nearest point of the box; 0 inside it.
fn distance_to(eye: Vec3, (min, max): Bounds) -> f32 {
    eye.clamp(min, max).distance(eye)
}

/// Whether any of the box is on the inner side of every plane.
fn in_frustum(frustum: &[Vec4; 6], (min, max): Bounds) -> bool {
    frustum.iter().all(|plane| {
        let normal = plane.truncate();
        let farthest = Vec3::select(normal.cmpge(Vec3::ZERO), max, min);
        normal.dot(farthest) + plane.w >= 0.0
    })
}

/// Whether a built cell submits draws: its box grown by `grow` touches the frustum and lies
/// within `end` metres of `eye`.
pub(crate) fn is_drawn(
    frustum: &[Vec4; 6],
    eye: Vec3,
    bounds: Bounds,
    grow: f32,
    end: f32,
) -> bool {
    in_frustum(frustum, grown(bounds, grow)) && in_reach(eye, bounds, grow, end)
}

/// Up to `cap` of `candidates` to build now: those in the frustum first, then the nearest.
pub(crate) fn build_order(
    eye: Vec3,
    frustum: &[Vec4; 6],
    candidates: &[(CellCoord, Bounds)],
    grow: f32,
    cap: usize,
) -> Vec<CellCoord> {
    let mut keyed: Vec<(bool, f32, CellCoord)> = candidates
        .iter()
        .map(|&(cell, bounds)| {
            let bounds = grown(bounds, grow);
            (!in_frustum(frustum, bounds), distance_to(eye, bounds), cell)
        })
        .collect();
    // Stable, so equally near cells keep the candidates' order.
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    keyed
        .into_iter()
        .take(cap)
        .map(|(_, _, cell)| cell)
        .collect()
}

/// How many of a cell part's instances each level draws, as `[Low, Medium, High, Ultra]`.
/// `ranks` are the instances' ranks in ascending order; a level draws those below its share of
/// the placed density, so each count is a prefix of the next level's.
pub(crate) fn level_counts(ranks: &[f32]) -> [u32; 4] {
    [
        ScatterDetail::Low,
        ScatterDetail::Medium,
        ScatterDetail::High,
        ScatterDetail::Ultra,
    ]
    .map(|level| {
        let below = ranks.partition_point(|&rank| rank < level.share());
        u32::try_from(below).expect("a 16 m cell holds far fewer than u32::MAX pieces")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lens;
    use crate::lights::extract_frustum_planes;
    const GROUND_CELL: f32 = 16.0;

    /// The eye every test stands at, 1 m up, on the cell border z = 0.
    const EYE: Vec3 = Vec3::new(8.0, 1.0, 0.0);

    fn frustum_toward(target: Vec3) -> [Vec4; 6] {
        let view = glam::camera::rh::view::look_at_mat4(EYE, target, Vec3::Y);
        let projection = Lens {
            vertical_fov: 1.0,
            near: 0.1,
        }
        .projection(16.0 / 9.0);
        extract_frustum_planes(&(projection * view))
    }

    /// Looking down -Z, the way the grass strip lies.
    fn frustum_ahead() -> [Vec4; 6] {
        frustum_toward(EYE + Vec3::new(0.0, 0.0, -100.0))
    }

    fn cell(x: i32, z: i32) -> CellCoord {
        CellCoord { x, z }
    }

    fn cell_bounds(c: CellCoord) -> Bounds {
        let min = Vec3::new(c.x as f32 * GROUND_CELL, 0.0, c.z as f32 * GROUND_CELL);
        (min, min + Vec3::new(GROUND_CELL, 0.0, GROUND_CELL))
    }

    /// A 16 m square at the eye's height whose nearest point is `distance` metres straight
    /// ahead of the eye (down -Z).
    fn cell_ahead(distance: f32) -> Bounds {
        (
            Vec3::new(0.0, 1.0, -distance - GROUND_CELL),
            Vec3::new(GROUND_CELL, 1.0, -distance),
        )
    }

    fn sorted(mut cells: Vec<CellCoord>) -> Vec<CellCoord> {
        cells.sort();
        cells
    }

    #[test]
    fn a_cell_behind_the_camera_is_not_drawn() {
        let behind = (Vec3::new(0.0, 1.0, 10.0), Vec3::new(16.0, 1.0, 26.0));

        let drawn = is_drawn(&frustum_ahead(), EYE, behind, 0.0, 60.0);

        assert!(!drawn);
    }

    #[test]
    fn a_cell_far_to_the_side_of_the_view_is_not_drawn() {
        let beside = (Vec3::new(500.0, 1.0, -40.0), Vec3::new(516.0, 1.0, -24.0));

        let drawn = is_drawn(&frustum_ahead(), EYE, beside, 0.0, 600.0);

        assert!(!drawn);
    }

    #[test]
    fn a_cell_past_the_fade_end_is_not_drawn() {
        let frustum = frustum_ahead();

        let past = is_drawn(&frustum, EYE, cell_ahead(61.0), 0.0, 60.0);
        let inside = is_drawn(&frustum, EYE, cell_ahead(59.0), 0.0, 60.0);

        assert!(!past, "61 m ahead is past a 60 m end");
        assert!(inside, "59 m ahead is inside a 60 m end");
    }

    #[test]
    fn a_piece_radius_grows_the_cell_toward_the_eye() {
        let frustum = frustum_ahead();

        let reached = is_drawn(&frustum, EYE, cell_ahead(61.0), 2.0, 60.0);
        let still_past = is_drawn(&frustum, EYE, cell_ahead(63.0), 2.0, 60.0);

        assert!(reached, "61 m minus 2 m of radius is 59 m");
        assert!(!still_past, "63 m minus 2 m of radius is 61 m");
    }

    #[test]
    fn a_piece_radius_grows_the_far_side_toward_an_eye_below_the_cell() {
        let behind = |distance: f32| {
            (
                Vec3::new(0.0, 1.0, distance),
                Vec3::new(16.0, 1.0, distance + GROUND_CELL),
            )
        };

        assert!(in_reach(EYE, behind(61.0), 2.0, 60.0), "61 m minus 2 m");
        assert!(!in_reach(EYE, behind(63.0), 2.0, 60.0), "63 m minus 2 m");
    }

    #[test]
    fn a_cell_is_freed_only_past_one_cell_beyond_the_end() {
        assert!(
            !should_free(EYE, cell_ahead(76.0), 0.0, 60.0),
            "exactly 76 m"
        );
        assert!(should_free(EYE, cell_ahead(77.0), 0.0, 60.0), "77 m");
    }

    #[test]
    fn a_cell_in_reach_is_one_within_the_end_counting_the_radius() {
        assert!(in_reach(EYE, cell_ahead(59.5), 0.0, 60.0));
        assert!(!in_reach(EYE, cell_ahead(60.5), 0.0, 60.0));
        assert!(in_reach(EYE, cell_ahead(61.0), 2.0, 60.0));
        assert!(!in_reach(EYE, cell_ahead(63.0), 2.0, 60.0));
    }

    #[test]
    fn cells_within_a_reach_are_those_whose_square_the_reach_touches() {
        let eye = Vec3::new(8.0, 1.0, 8.0);

        let cells = sorted(cells_within(eye, 16.0));

        let expected: Vec<CellCoord> = (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| cell(x, z)))
            .collect();
        assert_eq!(cells, expected, "the eye's cell and its eight neighbours");
    }

    #[test]
    fn the_cell_under_a_negative_eye_is_found_by_floor() {
        let eye = Vec3::new(-1.0, 1.0, -1.0);

        let cells = cells_within(eye, 0.5);

        assert_eq!(cells, vec![cell(-1, -1)]);
    }

    #[test]
    fn cells_build_nearest_first_at_most_four_per_frame() {
        let frustum = frustum_ahead();
        let candidates: Vec<(CellCoord, Bounds)> = [
            cell(0, -3),
            cell(0, 0),
            cell(0, -1),
            cell(0, -5),
            cell(0, -2),
            cell(0, -4),
            cell(0, -6),
        ]
        .into_iter()
        .map(|c| (c, cell_bounds(c)))
        .collect();

        let built = build_order(EYE, &frustum, &candidates, 0.0, MAX_CELL_BUILDS_PER_FRAME);

        assert_eq!(
            built,
            vec![cell(0, -1), cell(0, -2), cell(0, -3), cell(0, -4)],
            "the four nearest cells in view, nearest first; cell (0, 0) is behind"
        );
    }

    #[test]
    fn the_build_order_puts_cells_outside_the_view_after_those_inside() {
        let frustum = frustum_ahead();
        let candidates: Vec<(CellCoord, Bounds)> =
            [cell(0, 1), cell(0, -2), cell(0, 0), cell(0, -1)]
                .into_iter()
                .map(|c| (c, cell_bounds(c)))
                .collect();

        let built = build_order(EYE, &frustum, &candidates, 0.0, 16);

        assert_eq!(
            built,
            vec![cell(0, -1), cell(0, -2), cell(0, 0), cell(0, 1)],
            "in view nearest first, then behind nearest first"
        );
    }

    #[test]
    fn a_camera_at_the_edge_does_not_rebuild_each_frame() {
        for step in 0..240 {
            let distance = step as f32 + 0.5;
            let bounds = cell_ahead(distance);

            let build = in_reach(EYE, bounds, 0.0, 60.0);
            let free = should_free(EYE, bounds, 0.0, 60.0);

            assert_eq!(build, distance < 60.0, "build at {distance} m");
            assert_eq!(free, distance > 76.0, "free at {distance} m");
            assert!(!(build && free), "built and freed at once at {distance} m");
        }
    }
}

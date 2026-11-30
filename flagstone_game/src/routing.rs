//! Walking routes over the voxel grid: which cells a pawn can stand on and the shortest
//! way between them.
//!
//! A cell is a block position naming where the pawn's feet are. Routing belongs to the
//! strategy line (ADR-0019): what a pawn can stand on is a pawn rule, so it reads
//! [`VoxelGrid`] through `is_solid_at` and nothing else.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// The most cells one search expands before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: ground in the cell below and air in
/// `cell` and the two above it (the capsule is 2.3 m tall).
pub fn standable(_grid: &VoxelGrid, _cell: BlockPos) -> bool {
    todo!("routing::standable")
}

/// The cell holding `feet`, flooring each axis.
pub fn feet_cell(_feet: Vec3) -> BlockPos {
    todo!("routing::feet_cell")
}

/// The shortest walk from `start` to a cell for which `is_goal` holds, as the cells to
/// stand in, `start` first and the goal last; a `start` that is a goal gives just itself.
///
/// A step moves one cell north, south, east or west and may go up or down one block. Going
/// up needs a fourth cell of air above the current feet. A `start` that is not standable
/// is moved to the standable cell one above or one below it, and `None` is returned when
/// neither is. `toward` steers the search (Manhattan distance); it does not have to be a
/// goal. Ties break by lowest total cost, then lowest cost so far, then first found, so the
/// same grid always gives the same route. `None` when no goal is reachable or `budget`
/// cells were expanded first.
pub fn route(
    _grid: &VoxelGrid,
    _start: BlockPos,
    _is_goal: impl Fn(BlockPos) -> bool,
    _toward: BlockPos,
    _budget: usize,
) -> Option<Vec<BlockPos>> {
    todo!("routing::route")
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Ground one block thick under `x_range` and `z_range`: feet cells are at y = 1.
    fn ground(
        x_range: std::ops::RangeInclusive<i32>,
        z_range: std::ops::RangeInclusive<i32>,
    ) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator().fill_region(
            at(*x_range.start(), 0, *z_range.start()),
            at(*x_range.end(), 0, *z_range.end()),
            0,
        );
        grid
    }

    /// A strip one cell wide along x, so a route cannot go around anything on it.
    fn strip(last_x: i32) -> VoxelGrid {
        ground(0..=last_x, 0..=0)
    }

    fn place(grid: &mut VoxelGrid, cell: BlockPos) {
        grid.mutator().place(cell, 0, None);
    }

    fn to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |cell| cell == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = ground(0..=6, 0..=6);

        assert!(standable(&grid, at(2, 1, 2)), "open ground");
        assert!(!standable(&grid, at(2, 0, 2)), "inside the ground");
        assert!(!standable(&grid, at(2, 2, 2)), "floating one cell up");
        assert!(!standable(&grid, at(9, 1, 9)), "no ground there at all");

        place(&mut grid, at(4, 4, 4));
        assert!(
            standable(&grid, at(4, 1, 4)),
            "three cells of air from the feet up is enough"
        );
        place(&mut grid, at(5, 3, 5));
        assert!(
            !standable(&grid, at(5, 1, 5)),
            "a block in the third cell of air leaves too little room"
        );
        place(&mut grid, at(6, 2, 6));
        assert!(!standable(&grid, at(6, 1, 6)), "a block at head height");
        place(&mut grid, at(1, 1, 1));
        assert!(!standable(&grid, at(1, 1, 1)), "a block in the feet cell");
        assert!(standable(&grid, at(1, 2, 1)), "the top of that block");
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(3.5, 1.0, 0.5)), at(3, 1, 0));
        assert_eq!(feet_cell(Vec3::new(-0.2, 4.99, -3.5)), at(-1, 4, -4));
        assert_eq!(feet_cell(Vec3::new(0.0, 0.0, 0.0)), at(0, 0, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = strip(8);

        let found = to(&grid, at(0, 1, 0), at(5, 1, 0));

        let expected: Vec<BlockPos> = (0..=5).map(|x| at(x, 1, 0)).collect();
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_start_that_is_a_goal_routes_to_itself() {
        let grid = strip(8);

        let found = to(&grid, at(3, 1, 0), at(3, 1, 0));

        assert_eq!(found, Some(vec![at(3, 1, 0)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = strip(10);
        place(&mut grid, at(5, 1, 0));

        let found = to(&grid, at(0, 1, 0), at(10, 1, 0));

        let mut expected: Vec<BlockPos> = (0..=4).map(|x| at(x, 1, 0)).collect();
        expected.push(at(5, 2, 0));
        expected.extend((6..=10).map(|x| at(x, 1, 0)));
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = strip(10);
        place(&mut grid, at(5, 1, 0));
        place(&mut grid, at(5, 2, 0));

        let found = to(&grid, at(0, 1, 0), at(10, 1, 0));

        assert_eq!(found, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut grid = strip(10);
        place(&mut grid, at(5, 1, 0));
        assert!(
            to(&grid, at(0, 1, 0), at(10, 1, 0)).is_some(),
            "setup: the rise can be climbed with room above"
        );

        place(&mut grid, at(4, 4, 0));

        let found = to(&grid, at(0, 1, 0), at(10, 1, 0));
        assert_eq!(
            found, None,
            "a block in the fourth cell above the feet stops the climb"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = ground(0..=10, 0..=10);
        for wall in [at(4, 1, 5), at(6, 1, 5), at(5, 1, 4), at(5, 1, 6)] {
            place(&mut grid, wall);
            place(&mut grid, wall + BlockPos::Y);
        }

        let found = to(&grid, at(0, 1, 0), at(5, 1, 5));

        assert_eq!(found, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = ground(0..=40, 0..=2);
        let goal = at(30, 1, 0);

        let starved = route(&grid, at(0, 1, 0), |cell| cell == goal, goal, 5);
        let fed = route(
            &grid,
            at(0, 1, 0),
            |cell| cell == goal,
            goal,
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(starved, None, "five expansions cannot cross 30 cells");
        assert_eq!(fed.map(|cells| cells.len()), Some(31));
    }

    #[test]
    fn a_start_inside_the_ground_routes_from_the_cell_above() {
        let grid = strip(8);

        let found = to(&grid, at(3, 0, 0), at(6, 1, 0));

        let expected: Vec<BlockPos> = (3..=6).map(|x| at(x, 1, 0)).collect();
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_start_one_cell_above_the_ground_routes_from_the_cell_below() {
        let grid = strip(8);

        let found = to(&grid, at(3, 2, 0), at(6, 1, 0));

        let expected: Vec<BlockPos> = (3..=6).map(|x| at(x, 1, 0)).collect();
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_start_far_from_any_ground_has_no_route() {
        let grid = strip(8);

        let found = to(&grid, at(3, 5, 0), at(6, 1, 0));

        assert_eq!(found, None);
    }

    fn rolling_ground(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (index, height) in heights.iter().enumerate() {
            let (x, z) = (index as i32 % 8, index as i32 / 8);
            grid.mutator()
                .fill_region(at(x, 0, z), at(x, height - 1, z), 0);
        }
        grid
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            mut heights in proptest::collection::vec(1i32..=2, 64),
            flat in any::<bool>(),
            (sx, sz, gx, gz) in (0i32..8, 0i32..8, 0i32..8, 0i32..8),
        ) {
            if flat {
                heights = vec![heights[0]; 64];
            }
            let grid = rolling_ground(&heights);
            let top = |x: i32, z: i32| heights[(z * 8 + x) as usize];
            let start = at(sx, top(sx, sz), sz);
            let goal = at(gx, top(gx, gz), gz);

            // Neighbouring columns differ by at most one block and nothing is overhead, so
            // every goal is reachable.
            let cells = to(&grid, start, goal).expect("a route exists over gentle ground");

            prop_assert_eq!(cells.first().copied(), Some(start));
            prop_assert_eq!(cells.last().copied(), Some(goal));
            for cell in &cells {
                prop_assert!(standable(&grid, *cell), "{cell} is not standable");
            }
            for pair in cells.windows(2) {
                let step = pair[1] - pair[0];
                prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "{:?}", pair);
                prop_assert!(step.y.abs() <= 1, "{:?}", pair);
            }
            let manhattan = ((gx - sx).abs() + (gz - sz).abs()) as usize;
            prop_assert!(cells.len() > manhattan, "shorter than the straight-line distance");
            if flat {
                prop_assert_eq!(cells.len(), manhattan + 1, "flat ground has a shortest route");
            }
            let same_grid = rolling_ground(&heights);
            let from_same_grid = to(&same_grid, start, goal);
            let again = to(&grid, start, goal);
            prop_assert_eq!(from_same_grid.as_ref(), Some(&cells));
            prop_assert_eq!(again.as_ref(), Some(&cells));
        }
    }
}

//! Where a pawn can walk: standable cells over the voxel grid and a deterministic route
//! between them. The rules here are the strategy line's own; they agree with the character
//! controller by construction (one-block steps, a capsule 2.3 m tall), not by import.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Expansions a search may make before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and three cells of
/// air from the feet up.
pub fn standable(_grid: &VoxelGrid, _cell: BlockPos) -> bool {
    false
}

/// The cell holding a pawn's feet at `feet`.
pub fn feet_cell(_feet: Vec3) -> BlockPos {
    BlockPos::ZERO
}

/// The cells to walk through, in order and excluding the start, from `start` to the nearest
/// cell satisfying `is_goal`; empty when `start` is itself a goal. `toward` steers the
/// search. `None` when no goal is reachable within `budget` expansions.
pub fn route(
    _grid: &VoxelGrid,
    _start: BlockPos,
    _is_goal: impl Fn(BlockPos) -> bool,
    _toward: BlockPos,
    _budget: usize,
) -> Option<Vec<BlockPos>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Y of the topmost ground block; pawns stand with their feet one cell above.
    const GROUND: i32 = 4;
    const FEET: i32 = GROUND + 1;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn grid_of(blocks: impl IntoIterator<Item = BlockPos>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for pos in blocks {
            grid.mutator().place(pos, 1, None);
        }
        grid
    }

    /// A ground plane of `width` x `depth` blocks.
    fn plane(width: i32, depth: i32) -> Vec<BlockPos> {
        (0..width)
            .flat_map(|x| (0..depth).map(move |z| cell(x, GROUND, z)))
            .collect()
    }

    /// A full-depth column of blocks at `x` from the ground up through `top`.
    fn wall(x: i32, depth: i32, top: i32) -> Vec<BlockPos> {
        (0..depth)
            .flat_map(|z| (GROUND + 1..=top).map(move |y| cell(x, y, z)))
            .collect()
    }

    fn goal_at(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |c| c == goal
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, goal_at(goal), goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let ground = plane(10, 10);
        let with = |extra: BlockPos| {
            let blocks = ground.iter().copied().chain([extra]);
            grid_of(blocks)
        };
        let spot = cell(5, FEET, 5);

        assert!(standable(&grid_of(ground.clone()), spot), "bare ground");
        assert!(
            !standable(&grid_of(ground.clone()), cell(5, FEET + 1, 5)),
            "a cell with air below has no ground"
        );
        assert!(!standable(&grid_of([]), spot), "nothing under the feet");
        assert!(
            !standable(&with(cell(5, FEET, 5)), spot),
            "feet inside a block"
        );
        assert!(
            !standable(&with(cell(5, FEET + 1, 5)), spot),
            "block at the knees"
        );
        assert!(
            !standable(&with(cell(5, FEET + 2, 5)), spot),
            "block where the head is"
        );
        assert!(
            standable(&with(cell(5, FEET + 3, 5)), spot),
            "three cells of air are enough"
        );
        assert!(
            standable(&with(cell(6, FEET, 5)), spot),
            "a block beside the pawn does not matter"
        );
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(2.5, 5.0, 3.9)), cell(2, 5, 3));
        assert_eq!(feet_cell(Vec3::new(-0.1, 5.99, -2.5)), cell(-1, 5, -3));
        assert_eq!(feet_cell(Vec3::new(7.0, 0.0, 0.0)), cell(7, 0, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = grid_of(plane(12, 8));

        let found = route_to(&grid, cell(2, FEET, 3), cell(7, FEET, 3));

        let expected: Vec<_> = (3..=7).map(|x| cell(x, FEET, 3)).collect();
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_route_from_a_goal_cell_is_empty() {
        let grid = grid_of(plane(6, 6));

        let found = route_to(&grid, cell(2, FEET, 2), cell(2, FEET, 2));

        assert_eq!(found, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let blocks = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 1));
        let grid = grid_of(blocks);

        let found = route_to(&grid, cell(2, FEET, 3), cell(8, FEET, 3));

        let expected = vec![
            cell(3, FEET, 3),
            cell(4, FEET, 3),
            cell(5, FEET + 1, 3),
            cell(6, FEET, 3),
            cell(7, FEET, 3),
            cell(8, FEET, 3),
        ];
        assert_eq!(found, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let blocks = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 2));
        let grid = grid_of(blocks);

        let found = route_to(&grid, cell(2, FEET, 3), cell(8, FEET, 3));

        assert_eq!(found, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let rise = plane(12, 8).into_iter().chain(wall(5, 8, GROUND + 1));
        let open = grid_of(rise.clone());
        let ceiling = (0..8).map(|z| cell(4, FEET + 3, z));
        let low = grid_of(rise.chain(ceiling));

        let free = route_to(&open, cell(2, FEET, 3), cell(8, FEET, 3));
        let under_ceiling = route_to(&low, cell(2, FEET, 3), cell(8, FEET, 3));

        assert!(free.is_some(), "without the ceiling the rise is climbable");
        assert_eq!(
            under_ceiling, None,
            "a block over the step cell stops the climb"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let ring: Vec<_> = (4..=6)
            .flat_map(|x| (4..=6).map(move |z| (x, z)))
            .filter(|&(x, z)| (x, z) != (5, 5))
            .flat_map(|(x, z)| [cell(x, FEET, z), cell(x, FEET + 1, z)])
            .collect();
        let grid = grid_of(plane(11, 11).into_iter().chain(ring));

        let found = route_to(&grid, cell(1, FEET, 1), cell(5, FEET, 5));

        assert_eq!(found, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = grid_of(plane(40, 6));
        let (start, goal) = (cell(2, FEET, 3), cell(30, FEET, 3));

        let starved = route(&grid, start, goal_at(goal), goal, 5);
        let funded = route(&grid, start, goal_at(goal), goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "five expansions do not cross 28 cells");
        let funded = funded.expect("the full budget finds the way");
        assert_eq!(funded.len(), 28);
        assert_eq!(funded.last(), Some(&goal));
    }

    #[test]
    fn a_start_on_a_slope_tries_the_cells_above_and_below() {
        let grid = grid_of(plane(10, 6));

        let from_air = route_to(&grid, cell(2, FEET + 1, 3), cell(6, FEET, 3));
        let from_ground = route_to(&grid, cell(2, FEET - 1, 3), cell(6, FEET, 3));

        assert!(from_air.is_some(), "one cell above a standable cell");
        assert!(from_ground.is_some(), "one cell below a standable cell");
    }

    #[test]
    fn a_start_two_cells_off_the_ground_has_no_route() {
        let grid = grid_of(plane(10, 6));

        let found = route_to(&grid, cell(2, FEET + 2, 3), cell(6, FEET, 3));

        assert_eq!(found, None);
    }

    /// An 8x8 stretch of ground whose column heights are `heights` (each `GROUND` or one
    /// more), so any column is a one-block step from its neighbours.
    fn rolling(heights: &[bool]) -> Vec<BlockPos> {
        let mut blocks = Vec::new();
        for (i, &raised) in heights.iter().enumerate() {
            let (x, z) = ((i % 8) as i32, (i / 8) as i32);
            blocks.push(cell(x, GROUND, z));
            if raised {
                blocks.push(cell(x, GROUND + 1, z));
            }
        }
        blocks
    }

    fn feet_of(heights: &[bool], x: i32, z: i32) -> BlockPos {
        let raised = heights[(z * 8 + x) as usize];
        cell(x, FEET + i32::from(raised), z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8_i32, 0..8_i32, 0..8_i32, 0..8_i32),
        ) {
            let grid = grid_of(rolling(&heights));
            let start = feet_of(&heights, sx, sz);
            let goal = feet_of(&heights, gx, gz);

            let found = route_to(&grid, start, goal);

            let path = found.ok_or_else(|| TestCaseError::fail("one-block steps are always routable"))?;
            prop_assert_eq!(path.last().copied().unwrap_or(start), goal);
            let mut previous = start;
            for step in path {
                prop_assert!(standable(&grid, step), "{step} is not standable");
                let flat = (step.x - previous.x).abs() + (step.z - previous.z).abs();
                prop_assert_eq!(flat, 1, "{} to {} is not one horizontal move", previous, step);
                prop_assert!((step.y - previous.y).abs() <= 1, "{previous} to {step} jumps");
                previous = step;
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8_i32, 0..8_i32, 0..8_i32, 0..8_i32),
        ) {
            let mut blocks = rolling(&heights);
            let forward = grid_of(blocks.clone());
            blocks.reverse();
            let backward = grid_of(blocks);
            let start = feet_of(&heights, sx, sz);
            let goal = feet_of(&heights, gx, gz);

            let first = route_to(&forward, start, goal);
            let again = route_to(&forward, start, goal);
            let reordered = route_to(&backward, start, goal);

            prop_assert!(first.is_some(), "one-block steps are always routable");
            prop_assert_eq!(&first, &again);
            prop_assert_eq!(&first, &reordered);
        }
    }
}

//! Where a pawn can stand and how it walks between standing places over the voxel grid.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Search expansions after which [`route`] gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: a solid block below and three cells of
/// air from the feet up (the capsule is 2.3 m tall).
pub fn standable(_grid: &VoxelGrid, _cell: BlockPos) -> bool {
    todo!("routing::standable")
}

/// The cell holding `feet`: each coordinate floored.
pub fn feet_cell(_feet: Vec3) -> BlockPos {
    todo!("routing::feet_cell")
}

/// A shortest walk over standable cells from `start` to the first cell `is_goal` accepts.
///
/// The route lists the cells to stand in, the start cell first and the goal last; a start that
/// is already a goal routes to just itself. A start that is not standable is replaced by the
/// standable cell one above it, else one below it (a pawn on a slope); with neither there is
/// no route. Steps go to the four horizontal neighbours and up or down one block; stepping up
/// needs a fourth air cell above the current feet, stepping down a fourth air cell above the
/// lower cell. The search is A* with a Manhattan heuristic towards `toward`, ties broken by
/// (f, g, insertion order), and gives up with `None` after `budget` expansions.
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

    const SIZE: i32 = 8;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Solid ground one block thick under `0..SIZE` in x and z, its top face at y = 1, so the
    /// feet cells are at y = 1.
    fn flat_ground() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIZE {
            for z in 0..SIZE {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn solid(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    /// A one-block rise across the whole width: ground two blocks thick at x = 3 and 4.
    fn ground_with_a_rise() -> VoxelGrid {
        let mut grid = flat_ground();
        for x in 3..=4 {
            for z in 0..SIZE {
                solid(&mut grid, x, 1, z);
            }
        }
        grid
    }

    fn reaching(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |c| c == goal
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, reaching(goal), goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = flat_ground();
        solid(&mut grid, 4, 3, 4);
        solid(&mut grid, 5, 4, 5);
        solid(&mut grid, 6, 2, 6);
        solid(&mut grid, 7, 1, 7);
        grid.mutator().remove(cell(3, 0, 3));

        assert!(standable(&grid, cell(1, 1, 1)), "open ground");
        assert!(!standable(&grid, cell(1, 2, 1)), "no ground below");
        assert!(!standable(&grid, cell(1, 0, 1)), "inside the ground");
        assert!(!standable(&grid, cell(3, 1, 3)), "the ground block is gone");
        assert!(
            !standable(&grid, cell(4, 1, 4)),
            "the third air cell is blocked"
        );
        assert!(
            !standable(&grid, cell(6, 1, 6)),
            "the second air cell is blocked"
        );
        assert!(
            !standable(&grid, cell(7, 1, 7)),
            "the feet cell itself is solid"
        );
        assert!(
            standable(&grid, cell(5, 1, 5)),
            "a block above the fourth cell does not matter"
        );
    }

    #[test]
    fn feet_cell_floors_each_coordinate() {
        assert_eq!(feet_cell(Vec3::new(2.7, 1.05, -0.2)), cell(2, 1, -1));
        assert_eq!(feet_cell(Vec3::new(3.0, 1.0, 3.0)), cell(3, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-2.0, -0.01, 0.99)), cell(-2, -1, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 1, 2), cell(5, 1, 2));

        assert_eq!(
            route,
            Some(vec![
                cell(0, 1, 2),
                cell(1, 1, 2),
                cell(2, 1, 2),
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2),
            ])
        );
    }

    #[test]
    fn a_start_that_is_a_goal_routes_to_itself() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(2, 1, 2), cell(2, 1, 2));

        assert_eq!(route, Some(vec![cell(2, 1, 2)]));
    }

    #[test]
    fn a_route_across_open_ground_takes_the_fewest_steps() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 1, 0), cell(4, 1, 3)).expect("open ground routes");

        assert_eq!(route.len(), 1 + 4 + 3, "a Manhattan-length walk");
        assert_eq!(route.first(), Some(&cell(0, 1, 0)));
        assert_eq!(route.last(), Some(&cell(4, 1, 3)));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = ground_with_a_rise();

        let route = route_to(&grid, cell(0, 1, 1), cell(7, 1, 1));

        assert_eq!(
            route,
            Some(vec![
                cell(0, 1, 1),
                cell(1, 1, 1),
                cell(2, 1, 1),
                cell(3, 2, 1),
                cell(4, 2, 1),
                cell(5, 1, 1),
                cell(6, 1, 1),
                cell(7, 1, 1),
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = flat_ground();
        for z in 0..SIZE {
            solid(&mut grid, 3, 1, z);
            solid(&mut grid, 3, 2, z);
        }

        let route = route_to(&grid, cell(0, 1, 1), cell(6, 1, 1));

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let open = ground_with_a_rise();
        let mut low_ceiling = ground_with_a_rise();
        for z in 0..SIZE {
            solid(&mut low_ceiling, 2, 4, z);
        }

        let free = route_to(&open, cell(0, 1, 1), cell(7, 1, 1));
        let blocked = route_to(&low_ceiling, cell(0, 1, 1), cell(7, 1, 1));

        assert!(free.is_some(), "the rise climbs without a ceiling");
        assert_eq!(
            blocked, None,
            "no fourth air cell above the feet below the rise"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = flat_ground();
        for y in 1..=3 {
            solid(&mut grid, 3, y, 4);
            solid(&mut grid, 5, y, 4);
            solid(&mut grid, 4, y, 3);
            solid(&mut grid, 4, y, 5);
        }

        let route = route_to(&grid, cell(0, 1, 0), cell(4, 1, 4));

        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = flat_ground();
        let goal = cell(7, 1, 7);

        let starved = route(&grid, cell(0, 1, 0), reaching(goal), goal, 5);
        let funded = route(
            &grid,
            cell(0, 1, 0),
            reaching(goal),
            goal,
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(starved, None, "a 14-step walk needs more than 5 expansions");
        assert_eq!(funded.map(|r| r.len()), Some(15));
    }

    #[test]
    fn a_start_inside_the_ground_steps_up_to_the_standable_cell() {
        let grid = ground_with_a_rise();

        let route = route_to(&grid, cell(3, 1, 1), cell(4, 2, 1));

        assert_eq!(route, Some(vec![cell(3, 2, 1), cell(4, 2, 1)]));
    }

    #[test]
    fn a_start_one_cell_above_the_ground_steps_down_to_the_standable_cell() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 2, 1), cell(2, 1, 1));

        assert_eq!(
            route,
            Some(vec![cell(0, 1, 1), cell(1, 1, 1), cell(2, 1, 1)])
        );
    }

    #[test]
    fn a_start_two_cells_above_the_ground_has_no_route() {
        let grid = flat_ground();

        let route = route_to(&grid, cell(0, 3, 1), cell(2, 1, 1));

        assert_eq!(route, None);
    }

    fn heights() -> impl Strategy<Value = Vec<i32>> {
        proptest::collection::vec(0..3_i32, 64)
    }

    /// Ground of the given column heights over an 8 by 8 area: column `(x, z)` has blocks
    /// from y = 0 up to `heights[x * 8 + z]`.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIZE {
            for z in 0..SIZE {
                for y in 0..=heights[(x * SIZE + z) as usize] {
                    solid(&mut grid, x, y, z);
                }
            }
        }
        grid
    }

    fn feet_on(heights: &[i32], x: i32, z: i32) -> BlockPos {
        cell(x, heights[(x * SIZE + z) as usize] + 1, z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in heights(),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            let grid = terrain(&heights);
            let start = feet_on(&heights, from.0, from.1);
            let goal = feet_on(&heights, to.0, to.1);

            let found = route_to(&grid, start, goal);

            if let Some(route) = found {
                prop_assert_eq!(route.first(), Some(&start));
                prop_assert_eq!(route.last(), Some(&goal));
                for c in &route {
                    prop_assert!(standable(&grid, *c), "{c:?} is not standable");
                }
                for pair in route.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "{:?}", pair);
                    prop_assert!(step.y.abs() <= 1, "{:?}", pair);
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in heights(),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            let start = feet_on(&heights, from.0, from.1);
            let goal = feet_on(&heights, to.0, to.1);

            let first = route_to(&terrain(&heights), start, goal);
            let second = route_to(&terrain(&heights), start, goal);

            prop_assert_eq!(first, second);
        }

        #[test]
        fn gentle_terrain_is_always_walkable(
            along_x in proptest::collection::vec(-1..=1_i32, SIZE as usize),
            along_z in proptest::collection::vec(-1..=1_i32, SIZE as usize),
            from in (0..SIZE, 0..SIZE),
            to in (0..SIZE, 0..SIZE),
        ) {
            // Neighbouring columns differ by at most one block, so every column connects.
            let ridge = |steps: &[i32]| -> Vec<i32> {
                steps.iter().scan(1, |level, step| {
                    *level = (*level + step).clamp(0, 2);
                    Some(*level)
                }).collect()
            };
            let (rx, rz) = (ridge(&along_x), ridge(&along_z));
            let heights: Vec<i32> = (0..SIZE)
                .flat_map(|x| (0..SIZE).map(move |z| (x, z)))
                .map(|(x, z)| (rx[x as usize] + rz[z as usize] - 1).clamp(0, 2))
                .collect();
            let grid = terrain(&heights);

            let found = route_to(
                &grid,
                feet_on(&heights, from.0, from.1),
                feet_on(&heights, to.0, to.1),
            );

            prop_assert!(found.is_some());
        }
    }
}

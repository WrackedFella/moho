//! Where a pawn can stand and the way between two such places, over the voxel grid.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Most cells a search expands before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn's feet can be in `cell`: solid ground below and the capsule's height of air
/// from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..BODY_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell a pair of feet at `feet` is in.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// Cells of air a standing pawn needs from its feet up: the capsule is 2.3 m tall.
const BODY_CELLS: i32 = 3;

const STEPS: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// The standable cells one move from `cell`: level, one up (with a fourth cell of air above
/// the feet to rise into) or one down.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> Vec<BlockPos> {
    let can_rise = !grid.is_solid_at(cell + BlockPos::Y * BODY_CELLS);
    let mut found = Vec::new();
    for step in STEPS {
        let beside = cell + step;
        for (rise, allowed) in [(0, true), (1, can_rise), (-1, true)] {
            let candidate = beside + BlockPos::Y * rise;
            if allowed && standable(grid, candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

/// The cells from the search's start to `goal`, read back from where each was reached from.
fn path_to(came_from: &HashMap<BlockPos, BlockPos>, goal: BlockPos) -> Vec<BlockPos> {
    let mut path = vec![goal];
    let mut at = goal;
    while let Some(&before) = came_from.get(&at) {
        path.push(before);
        at = before;
    }
    path.reverse();
    path
}

/// The cheapest way over standable cells from `start` to the first cell `is_goal` accepts,
/// `start` and the goal included, or `None` when none is found within `budget` expansions.
/// `toward` steers the search. A `start` that is not standable is moved to the cell above or
/// below it when that one is (a pawn on a slope).
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&cell| standable(grid, cell))?;
    let distance_left = |cell: BlockPos| (cell - toward).abs().element_sum();
    // Cheapest estimate first, then the deepest, then the earliest queued.
    let mut open = BinaryHeap::new();
    let mut cheapest = HashMap::from([(start, 0)]);
    let mut came_from = HashMap::new();
    let mut queued = 0_u64;
    open.push(Reverse((
        distance_left(start),
        Reverse(0),
        queued,
        start.to_array(),
    )));
    let mut expanded = 0;
    while let Some(Reverse((_, Reverse(cost), _, at))) = open.pop() {
        let cell = BlockPos::from_array(at);
        if cheapest.get(&cell).is_some_and(|&best| cost > best) {
            continue;
        }
        if is_goal(cell) {
            return Some(path_to(&came_from, cell));
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in neighbours(grid, cell) {
            let next_cost = cost + 1;
            if cheapest.get(&next).is_none_or(|&best| next_cost < best) {
                cheapest.insert(next, next_cost);
                came_from.insert(next, cell);
                queued += 1;
                open.push(Reverse((
                    next_cost + distance_left(next),
                    Reverse(next_cost),
                    queued,
                    next.to_array(),
                )));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Solid ground at `y = 0` over `x` in `0..width` and `z` in `0..depth`: feet stand at `y = 1`.
    fn floor(width: i32, depth: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(cell(0, 0, 0), cell(width - 1, 0, depth - 1), 0);
        grid
    }

    /// Ground one block wide along `z = 0` (and nothing beside it): the only way is along it.
    fn causeway(length: i32) -> VoxelGrid {
        floor(length, 1)
    }

    fn block(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 0, None);
    }

    fn reach(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = floor(10, 10);
        block(&mut grid, 7, 3, 7);
        block(&mut grid, 8, 2, 8);
        block(&mut grid, 2, 4, 2);

        assert!(standable(&grid, cell(5, 1, 5)), "open ground");
        assert!(
            standable(&grid, cell(2, 1, 2)),
            "a block four cells above the ground is clear of the head"
        );
        assert!(!standable(&grid, cell(5, 0, 5)), "inside the ground");
        assert!(!standable(&grid, cell(5, 2, 5)), "nothing under the feet");
        assert!(!standable(&grid, cell(5, 7, 5)), "in the air");
        assert!(
            !standable(&grid, cell(7, 1, 7)),
            "a block two cells above the feet touches the head"
        );
        assert!(
            !standable(&grid, cell(8, 1, 8)),
            "a block one cell above the feet touches the body"
        );
        assert!(
            !standable(&grid, cell(-1, 1, 5)),
            "beside the ground, not on it"
        );
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(1.5, 1.0, 5.5)), cell(1, 1, 5));
        assert_eq!(feet_cell(Vec3::new(1.99, 1.5, 5.01)), cell(1, 1, 5));
        assert_eq!(feet_cell(Vec3::new(-0.2, 3.0, -1.0)), cell(-1, 3, -1));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = floor(12, 12);

        let path = reach(&grid, cell(0, 1, 0), cell(6, 1, 0));

        let expected: Vec<BlockPos> = (0..=6).map(|x| cell(x, 1, 0)).collect();
        assert_eq!(path, Some(expected));
    }

    #[test]
    fn a_start_one_cell_off_the_ground_still_routes() {
        let grid = floor(8, 8);
        let goal = cell(6, 1, 6);

        let from_above = reach(&grid, cell(3, 2, 3), goal);
        let from_inside = reach(&grid, cell(3, 0, 3), goal);

        assert_eq!(from_above.and_then(|p| p.last().copied()), Some(goal));
        assert_eq!(from_inside.and_then(|p| p.last().copied()), Some(goal));
        assert_eq!(
            reach(&grid, cell(3, 4, 3), goal),
            None,
            "two cells off the ground is not a slope"
        );
    }

    #[test]
    fn a_route_to_the_start_is_the_start_alone() {
        let grid = floor(5, 5);

        let path = reach(&grid, cell(2, 1, 2), cell(2, 1, 2));

        assert_eq!(path, Some(vec![cell(2, 1, 2)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = causeway(9);
        for x in 3..=5 {
            block(&mut grid, x, 1, 0);
        }

        let path = reach(&grid, cell(0, 1, 0), cell(8, 1, 0));

        let heights = [1, 1, 1, 2, 2, 2, 1, 1, 1];
        let expected: Vec<BlockPos> = heights
            .iter()
            .enumerate()
            .map(|(x, &y)| cell(x as i32, y, 0))
            .collect();
        assert_eq!(path, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = causeway(9);
        block(&mut grid, 3, 1, 0);
        block(&mut grid, 3, 2, 0);

        let path = reach(&grid, cell(0, 1, 0), cell(6, 1, 0));

        assert_eq!(path, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let climb = |ceiling: bool| {
            let mut grid = causeway(5);
            block(&mut grid, 3, 1, 0);
            if ceiling {
                block(&mut grid, 2, 4, 0);
            }
            assert!(
                standable(&grid, cell(2, 1, 0)),
                "the cell below the ceiling is still a place to stand"
            );
            reach(&grid, cell(2, 1, 0), cell(3, 2, 0))
        };

        let open = climb(false);
        let under_a_ceiling = climb(true);

        assert_eq!(open, Some(vec![cell(2, 1, 0), cell(3, 2, 0)]));
        assert_eq!(under_a_ceiling, None);
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = causeway(9);
        for y in 1..=2 {
            block(&mut grid, 3, y, 0);
            block(&mut grid, 5, y, 0);
        }

        let path = reach(&grid, cell(0, 1, 0), cell(4, 1, 0));

        assert_eq!(path, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = floor(30, 30);
        let (start, goal) = (cell(0, 1, 0), cell(25, 1, 25));

        let starved = route(&grid, start, |c| c == goal, goal, 5);
        let funded = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "five expansions cannot cross the floor");
        assert_eq!(funded.expect("the floor is open").len(), 51);
    }

    #[test]
    fn the_goal_predicate_picks_the_nearest_accepted_cell() {
        let grid = floor(20, 3);

        let path = route(
            &grid,
            cell(0, 1, 1),
            |c| c.x == 4 || c.x == 15,
            cell(15, 1, 1),
            4096,
        )
        .expect("both columns are reachable");

        assert_eq!(path.last().map(|c| c.x), Some(4), "{path:?}");
    }

    fn column_heights() -> impl Strategy<Value = Vec<i32>> {
        proptest::collection::vec(1..=3_i32, 36)
    }

    /// A 6 x 6 patch of ground whose column at `(x, z)` is `heights[z * 6 + x]` blocks tall.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for z in 0..6 {
            for x in 0..6 {
                let top = heights[(z * 6 + x) as usize];
                grid.mutator()
                    .fill_region(cell(x, 0, z), cell(x, top - 1, z), 0);
            }
        }
        grid
    }

    fn stand_on(heights: &[i32], index: usize) -> BlockPos {
        let (x, z) = ((index % 6) as i32, (index / 6) as i32);
        cell(x, heights[index], z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in column_heights(),
            from in 0..36_usize,
            to in 0..36_usize,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (stand_on(&heights, from), stand_on(&heights, to));

            let found = reach(&grid, start, goal);

            if let Some(path) = found {
                prop_assert_eq!(path.first().copied(), Some(start));
                prop_assert_eq!(path.last().copied(), Some(goal));
                for &step in &path {
                    prop_assert!(standable(&grid, step), "{:?} is not standable", step);
                }
                for pair in path.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    prop_assert_eq!((b.x - a.x).abs() + (b.z - a.z).abs(), 1, "{:?} to {:?}", a, b);
                    prop_assert!((b.y - a.y).abs() <= 1, "{:?} to {:?}", a, b);
                    if b.y > a.y {
                        let fourth = cell(a.x, a.y + 3, a.z);
                        prop_assert!(!grid.is_solid_at(fourth), "climbed under {:?}", fourth);
                    }
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in column_heights(),
            from in 0..36_usize,
            to in 0..36_usize,
        ) {
            let grid = terrain(&heights);
            let (start, goal) = (stand_on(&heights, from), stand_on(&heights, to));

            let first = reach(&grid, start, goal);
            let second = reach(&terrain(&heights), start, goal);

            prop_assert_eq!(first, second);
        }
    }
}

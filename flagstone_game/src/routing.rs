//! Walking routes over the voxel ground: which cells a pawn can stand on and the cheapest way
//! between them.
//!
//! A cell names where the pawn's feet are. The ground is the block below it, and the capsule's
//! height of air stands above it.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions a search may spend before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and three cells of air
/// from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CLEARANCE).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// Cells of air from the feet up that a standing pawn needs: the capsule is 2.3 m tall.
const CLEARANCE: i32 = 3;

const HORIZONTAL: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// Search frontier entry, ordered by cost estimate, then cost so far, then insertion order.
type Frontier = BinaryHeap<Reverse<(i32, i32, usize, [i32; 3])>>;

/// The standable cells a pawn in `cell` can step to: level, one up (with a fourth cell of air
/// above its feet) or one down.
fn steps(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let can_climb = !grid.is_solid_at(cell + BlockPos::Y * CLEARANCE);
    HORIZONTAL.into_iter().flat_map(move |dir| {
        let level = cell + dir;
        [level, level + BlockPos::Y, level - BlockPos::Y]
            .into_iter()
            .enumerate()
            .filter(move |&(i, _)| i != 1 || can_climb)
            .map(|(_, next)| next)
            .filter(|&next| standable(grid, next))
    })
}

fn heuristic(from: BlockPos, toward: BlockPos) -> i32 {
    (from.x - toward.x).abs() + (from.z - toward.z).abs()
}

/// The cheapest walk from `start` to a cell satisfying `is_goal`, `toward` steering the search.
///
/// The walk lists every cell the pawn passes through, `start` first (or the standable cell one
/// above or below it when `start` is not standable) and the goal last. `None` when no walk
/// exists or the search spends `budget` expansions first.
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
    let mut frontier = Frontier::new();
    let mut best_cost: HashMap<[i32; 3], i32> = HashMap::from([(start.to_array(), 0)]);
    let mut came_from: HashMap<[i32; 3], [i32; 3]> = HashMap::new();
    let mut closed: HashSet<[i32; 3]> = HashSet::new();
    let mut inserted = 0;
    frontier.push(Reverse((
        heuristic(start, toward),
        0,
        inserted,
        start.to_array(),
    )));
    let mut expansions = 0;
    while let Some(Reverse((_, cost, _, key))) = frontier.pop() {
        if !closed.insert(key) {
            continue;
        }
        let cell = BlockPos::from_array(key);
        if is_goal(cell) {
            let mut walk = vec![cell];
            let mut at = key;
            while let Some(&previous) = came_from.get(&at) {
                walk.push(BlockPos::from_array(previous));
                at = previous;
            }
            walk.reverse();
            return Some(walk);
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        for next in steps(grid, cell) {
            let next_cost = cost + 1;
            let next_key = next.to_array();
            if closed.contains(&next_key)
                || best_cost.get(&next_key).is_some_and(|&c| c <= next_cost)
            {
                continue;
            }
            best_cost.insert(next_key, next_cost);
            came_from.insert(next_key, key);
            inserted += 1;
            frontier.push(Reverse((
                next_cost + heuristic(next, toward),
                next_cost,
                inserted,
                next_key,
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Ground one block thick (`y = 0`) over `x` in `0..=max_x` and `z` in `0..=max_z`; the
    /// cells to stand in are at `y = 1`.
    fn ground(max_x: i32, max_z: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..=max_x {
            for z in 0..=max_z {
                grid.mutator().place(BlockPos::new(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn fill_column(grid: &mut VoxelGrid, x: i32, z: i32, ys: std::ops::RangeInclusive<i32>) {
        for y in ys {
            grid.mutator().place(BlockPos::new(x, y, z), 1, None);
        }
    }

    /// A wall across the whole `z` extent of a strip at `x`, over `ys`.
    fn wall(grid: &mut VoxelGrid, x: i32, max_z: i32, ys: std::ops::RangeInclusive<i32>) {
        for z in 0..=max_z {
            fill_column(grid, x, z, ys.clone());
        }
    }

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn find(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(3.7, 5.0, -0.2)), cell(3, 5, -1));
        assert_eq!(feet_cell(Vec3::new(-2.5, 0.99, 7.0)), cell(-3, 0, 7));
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = VoxelGrid::new(16);
        fill_column(&mut grid, 2, 2, 0..=0);
        fill_column(&mut grid, 6, 2, 0..=1);
        fill_column(&mut grid, 8, 2, 0..=0);
        fill_column(&mut grid, 10, 2, 0..=0);
        fill_column(&mut grid, 12, 2, 0..=0);
        grid.mutator().place(cell(8, 2, 2), 1, None);
        grid.mutator().place(cell(10, 3, 2), 1, None);
        grid.mutator().place(cell(12, 4, 2), 1, None);

        assert!(standable(&grid, cell(2, 1, 2)), "ground below, open sky");
        assert!(!standable(&grid, cell(5, 1, 2)), "no ground below");
        assert!(
            !standable(&grid, cell(2, 2, 2)),
            "the ground is a cell down"
        );
        assert!(!standable(&grid, cell(6, 1, 2)), "the cell itself is solid");
        assert!(
            !standable(&grid, cell(8, 1, 2)),
            "a block where the head is"
        );
        assert!(
            !standable(&grid, cell(10, 1, 2)),
            "a block at the top of the capsule"
        );
        assert!(
            standable(&grid, cell(12, 1, 2)),
            "a block just above the capsule's three cells leaves room"
        );
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = ground(9, 4);

        let walk = find(&grid, cell(1, 1, 2), cell(6, 1, 2));

        assert_eq!(
            walk,
            Some(vec![
                cell(1, 1, 2),
                cell(2, 1, 2),
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2),
                cell(6, 1, 2),
            ])
        );
    }

    #[test]
    fn a_route_to_the_start_is_the_start_alone() {
        let grid = ground(4, 4);

        let walk = find(&grid, cell(2, 1, 2), cell(2, 1, 2));

        assert_eq!(walk, Some(vec![cell(2, 1, 2)]));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = ground(8, 2);
        wall(&mut grid, 4, 2, 1..=1);

        let walk = find(&grid, cell(1, 1, 1), cell(7, 1, 1));

        assert_eq!(
            walk,
            Some(vec![
                cell(1, 1, 1),
                cell(2, 1, 1),
                cell(3, 1, 1),
                cell(4, 2, 1),
                cell(5, 1, 1),
                cell(6, 1, 1),
                cell(7, 1, 1),
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut low = ground(8, 2);
        wall(&mut low, 4, 2, 1..=1);
        let mut grid = ground(8, 2);
        wall(&mut grid, 4, 2, 1..=2);

        let over_the_low_wall = find(&low, cell(1, 1, 1), cell(7, 1, 1));
        let walk = find(&grid, cell(1, 1, 1), cell(7, 1, 1));

        assert!(over_the_low_wall.is_some(), "one block fewer is a rise");
        assert_eq!(walk, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = ground(8, 2);
        wall(&mut open, 4, 2, 1..=1);
        let mut low_ceiling = ground(8, 2);
        wall(&mut low_ceiling, 4, 2, 1..=1);
        wall(&mut low_ceiling, 3, 2, 4..=4);

        let without_ceiling = find(&open, cell(1, 1, 1), cell(7, 1, 1));
        let with_ceiling = find(&low_ceiling, cell(1, 1, 1), cell(7, 1, 1));

        assert!(
            without_ceiling.is_some(),
            "the rise is climbable in the open"
        );
        assert!(
            standable(&low_ceiling, cell(3, 1, 1)),
            "the ceiling leaves the cell below it standable"
        );
        assert_eq!(
            with_ceiling, None,
            "the fourth cell above the feet is blocked"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut open = ground(10, 2);
        let mut enclosed = ground(10, 2);
        for grid in [&mut open, &mut enclosed] {
            fill_column(grid, 5, 1, 1..=2);
            fill_column(grid, 7, 1, 1..=2);
            fill_column(grid, 6, 0, 1..=2);
        }
        fill_column(&mut enclosed, 6, 2, 1..=2);

        let reachable = find(&open, cell(1, 1, 1), cell(6, 1, 1));
        let sealed = find(&enclosed, cell(1, 1, 1), cell(6, 1, 1));

        assert!(reachable.is_some(), "one open side leaves a way in");
        assert_eq!(sealed, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = ground(19, 19);
        let (start, goal) = (cell(0, 1, 0), cell(19, 1, 19));

        let starved = route(&grid, start, |c| c == goal, goal, 10);
        let funded = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "38 steps cannot be found in 10 expansions");
        assert_eq!(funded.expect("the budget covers it").len(), 39);
    }

    #[test]
    fn a_start_one_cell_off_the_ground_is_snapped_to_it() {
        let grid = ground(4, 4);
        let goal = cell(4, 1, 2);

        let from_above = find(&grid, cell(1, 2, 2), goal);
        let from_inside = find(&grid, cell(1, 0, 2), goal);
        let from_far_above = find(&grid, cell(1, 3, 2), goal);

        for walk in [from_above, from_inside] {
            let walk = walk.expect("one cell off still routes");
            assert_eq!(walk.first(), Some(&cell(1, 1, 2)));
            assert_eq!(walk.last(), Some(&goal));
        }
        assert_eq!(from_far_above, None, "two cells off is not on the ground");
    }

    #[test]
    fn a_goal_predicate_picks_the_nearest_cell_that_satisfies_it() {
        let grid = ground(9, 2);

        let walk = route(
            &grid,
            cell(1, 1, 1),
            |c| c.x >= 4,
            cell(9, 1, 1),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(walk.expect("a goal exists").last(), Some(&cell(4, 1, 1)));
    }

    /// Ground of `heights[x][z]` blocks over a 6 by 6 plane; neighbouring heights differ by
    /// at most one only when the strategy keeps them in `1..=2`.
    fn terrain(heights: &[Vec<i32>]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (x, column) in heights.iter().enumerate() {
            for (z, &height) in column.iter().enumerate() {
                fill_column(&mut grid, x as i32, z as i32, 0..=height - 1);
            }
        }
        grid
    }

    fn heights() -> impl Strategy<Value = Vec<Vec<i32>>> {
        proptest::collection::vec(proptest::collection::vec(1..=2i32, 6), 6)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in heights(),
            from in (0..6usize, 0..6usize),
            to in (0..6usize, 0..6usize),
        ) {
            let grid = terrain(&heights);
            let start = cell(from.0 as i32, heights[from.0][from.1], from.1 as i32);
            let goal = cell(to.0 as i32, heights[to.0][to.1], to.1 as i32);

            let walk = find(&grid, start, goal);

            let walk = walk.expect("one-block steps connect every column");
            prop_assert_eq!(walk.first(), Some(&start));
            prop_assert_eq!(walk.last(), Some(&goal));
            for c in &walk {
                prop_assert!(standable(&grid, *c), "{c} is not standable");
            }
            for pair in walk.windows(2) {
                let step = pair[1] - pair[0];
                prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "{:?}", pair);
                prop_assert!(step.y.abs() <= 1, "{:?}", pair);
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in heights(),
            from in (0..6usize, 0..6usize),
            to in (0..6usize, 0..6usize),
        ) {
            let start = cell(from.0 as i32, heights[from.0][from.1], from.1 as i32);
            let goal = cell(to.0 as i32, heights[to.0][to.1], to.1 as i32);

            let first = find(&terrain(&heights), start, goal);
            let second = find(&terrain(&heights), start, goal);

            prop_assert!(first.is_some(), "one-block steps connect every column");
            prop_assert_eq!(first, second);
        }
    }
}

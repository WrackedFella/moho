//! Where a pawn can walk: standable cells and the shortest route between them.
//!
//! Strategy-line domain code reading the voxel grid. What a pawn can stand on is a pawn rule,
//! so it lives here and not in `flagstone_voxel`.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions a search may spend before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground in the cell below and air in
/// the cell and the two above it, the capsule's height.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CAPSULE_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell holding a pawn's feet: each coordinate rounded down.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// Cells of air a standing pawn needs, from its feet up: the capsule is 2.3 m tall.
const CAPSULE_CELLS: i32 = 3;

/// The four horizontal steps.
const STEPS: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

/// A cell reached by the search, and the node it was reached from.
struct Node {
    cell: BlockPos,
    parent: Option<usize>,
    cost: i32,
}

/// The standable cells one step from `cell`: level, one block up (with headroom) or one down.
fn neighbours(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let headroom = !grid.is_solid_at(cell + BlockPos::Y * CAPSULE_CELLS);
    STEPS.into_iter().flat_map(move |step| {
        [0, 1, -1]
            .into_iter()
            .filter(move |&rise| rise != 1 || headroom)
            .map(move |rise| cell + step + BlockPos::Y * rise)
            .filter(|&next| standable(grid, next))
    })
}

/// The shortest walk from `start` to the nearest cell `is_goal` accepts, over standable cells.
///
/// A step moves one cell north, south, east or west and up or down at most one block; a step up
/// also needs air in the cell three above the cell it leaves (headroom). `toward` steers the
/// search and does not have to be a goal. A `start` that is not standable tries the cell above
/// and the cell below it first.
///
/// The route lists the cells after the start up to and including the goal, so a start that is
/// already a goal gives an empty route. `None` when no goal is reachable within `budget` node
/// expansions. The same grid and arguments always give the same route.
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
    let estimate = |cell: BlockPos| (cell - toward).abs().element_sum();
    let mut nodes = vec![Node {
        cell: start,
        parent: None,
        cost: 0,
    }];
    // Ordered by estimated total, then cost so far, then insertion order: no ties are left.
    let mut open = BinaryHeap::from([Reverse((estimate(start), 0, 0_usize))]);
    let mut best: HashMap<BlockPos, i32> = HashMap::from([(start, 0)]);
    let mut closed: HashSet<BlockPos> = HashSet::new();
    let mut expansions = 0;

    while let Some(Reverse((_, _, index))) = open.pop() {
        let (cell, cost) = (nodes[index].cell, nodes[index].cost);
        if !closed.insert(cell) {
            continue;
        }
        if is_goal(cell) {
            let mut cells = Vec::new();
            let mut at = index;
            while let Some(parent) = nodes[at].parent {
                cells.push(nodes[at].cell);
                at = parent;
            }
            cells.reverse();
            return Some(cells);
        }
        if expansions == budget {
            return None;
        }
        expansions += 1;
        for next in neighbours(grid, cell) {
            let next_cost = cost + 1;
            if closed.contains(&next) || best.get(&next).is_some_and(|&known| known <= next_cost) {
                continue;
            }
            best.insert(next, next_cost);
            open.push(Reverse((
                next_cost + estimate(next),
                next_cost,
                nodes.len(),
            )));
            nodes.push(Node {
                cell: next,
                parent: Some(index),
                cost: next_cost,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::VecDeque;
    use std::ops::RangeInclusive;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn grid_with(blocks: &[BlockPos]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for &block in blocks {
            grid.mutator().place(block, 1, None);
        }
        grid
    }

    /// Flat ground, its top block at `y = 0`, so pawns stand at `y = 1`.
    fn arena(xs: RangeInclusive<i32>, zs: RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn wide_arena() -> VoxelGrid {
        arena(-2..=12, -3..=3)
    }

    /// Fills the cells at `x` over the heights `ys` across the arena's whole width.
    fn wall(grid: &mut VoxelGrid, x: i32, ys: RangeInclusive<i32>) {
        for y in ys {
            for z in -3..=3 {
                grid.mutator().place(cell(x, y, z), 1, None);
            }
        }
    }

    fn reach(grid: &VoxelGrid, from: BlockPos, to: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, from, |c| c == to, to, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let ground = cell(0, 0, 0);
        let feet = cell(0, 1, 0);

        let open = grid_with(&[ground]);
        let no_ground = grid_with(&[]);
        let solid_at_feet = grid_with(&[ground, cell(0, 1, 0)]);
        let low_ceiling = grid_with(&[ground, cell(0, 2, 0)]);
        let ceiling_at_two = grid_with(&[ground, cell(0, 3, 0)]);
        let ceiling_at_three = grid_with(&[ground, cell(0, 4, 0)]);

        assert!(standable(&open, feet));
        assert!(!standable(&no_ground, feet), "nothing to stand on");
        assert!(!standable(&solid_at_feet, feet), "feet inside a block");
        assert!(!standable(&low_ceiling, feet), "head in a block");
        assert!(!standable(&ceiling_at_two, feet), "capsule top in a block");
        assert!(
            standable(&ceiling_at_three, feet),
            "the capsule is three cells tall, the fourth is free"
        );
        assert!(
            !standable(&open, cell(0, 2, 0)),
            "standing on air one cell above the ground"
        );
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(0.99, 1.0, 3.5)), cell(0, 1, 3));
        assert_eq!(feet_cell(Vec3::new(-0.01, 1.99, -2.5)), cell(-1, 1, -3));
        assert_eq!(feet_cell(Vec3::new(-1.0, -0.5, 0.0)), cell(-1, -1, 0));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = wide_arena();

        let route = reach(&grid, cell(0, 1, 0), cell(5, 1, 0)).expect("open ground");

        let straight: Vec<BlockPos> = (1..=5).map(|x| cell(x, 1, 0)).collect();
        assert_eq!(route, straight);
    }

    #[test]
    fn a_start_that_is_the_goal_gives_an_empty_route() {
        let grid = wide_arena();

        let route = reach(&grid, cell(3, 1, 0), cell(3, 1, 0));

        assert_eq!(route, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = wide_arena();
        wall(&mut grid, 4, 1..=1);

        let route =
            reach(&grid, cell(0, 1, 0), cell(8, 1, 0)).expect("a one block rise is walkable");

        let over: Vec<BlockPos> = (1..=8)
            .map(|x| cell(x, if x == 4 { 2 } else { 1 }, 0))
            .collect();
        assert_eq!(route, over);
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = wide_arena();
        wall(&mut grid, 4, 1..=2);

        let route = reach(&grid, cell(0, 1, 0), cell(8, 1, 0));

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = wide_arena();
        wall(&mut open, 4, 1..=1);
        let mut low = wide_arena();
        wall(&mut low, 4, 1..=1);
        // A lintel over the cell the pawn leaves: standable below it, but no room to step up.
        wall(&mut low, 3, 4..=4);

        let free = reach(&open, cell(0, 1, 0), cell(8, 1, 0));
        let bumped = reach(&low, cell(0, 1, 0), cell(8, 1, 0));

        assert!(
            standable(&low, cell(3, 1, 0)),
            "the pawn can stand under it"
        );
        assert!(free.is_some(), "without the lintel the rise is walkable");
        assert_eq!(bumped, None);
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = wide_arena();
        let goal = cell(8, 1, 0);
        for pos in [cell(7, 1, 0), cell(9, 1, 0), cell(8, 1, -1), cell(8, 1, 1)] {
            for y in 0..3 {
                grid.mutator().place(pos + BlockPos::Y * y, 1, None);
            }
        }

        let route = reach(&grid, cell(0, 1, 0), goal);

        assert!(
            standable(&grid, goal),
            "the goal itself is fine to stand on"
        );
        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = wide_arena();
        let goal = cell(10, 1, 0);

        let starved = route(&grid, cell(0, 1, 0), |c| c == goal, goal, 5);
        let funded = route(&grid, cell(0, 1, 0), |c| c == goal, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "ten steps cannot fit in five expansions");
        assert_eq!(funded.map(|r| r.len()), Some(10));
    }

    #[test]
    fn a_start_one_cell_off_the_ground_still_routes() {
        let grid = wide_arena();
        let goal = cell(4, 1, 0);

        let above = reach(&grid, cell(0, 2, 0), goal);
        let below = reach(&grid, cell(0, 0, 0), goal);
        let far_above = reach(&grid, cell(0, 4, 0), goal);

        assert_eq!(above.and_then(|r| r.last().copied()), Some(goal));
        assert_eq!(below.and_then(|r| r.last().copied()), Some(goal));
        assert_eq!(far_above, None, "only one cell of slack");
    }

    #[test]
    fn the_search_goes_around_an_obstacle_by_the_shortest_way() {
        let mut grid = wide_arena();
        // A wall across z = -3..=2 leaves the gap at z = 3.
        for z in -3..=2 {
            for y in 1..=3 {
                grid.mutator().place(cell(4, y, z), 1, None);
            }
        }

        let route = reach(&grid, cell(0, 1, 0), cell(8, 1, 0)).expect("the gap is open");

        assert!(route.contains(&cell(4, 1, 3)), "through the gap: {route:?}");
        assert_eq!(route.len(), 3 + 8 + 3, "no detour beyond the gap");
    }

    /// A random hill: column heights `1..=3` over `0..6` in x and z, each column solid from
    /// `y = 0` up to its height, so pawns stand at `y = height`.
    fn terrain(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (i, &height) in heights.iter().enumerate() {
            let (x, z) = ((i % 6) as i32, (i / 6) as i32);
            for y in 0..height {
                grid.mutator().place(cell(x, y, z), 1, None);
            }
        }
        grid
    }

    fn standing(heights: &[i32], x: i32, z: i32) -> BlockPos {
        cell(x, heights[(z * 6 + x) as usize], z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(1..=2_i32, 36),
            (sx, sz, gx, gz) in (0..6_i32, 0..6_i32, 0..6_i32, 0..6_i32),
        ) {
            let grid = terrain(&heights);
            let start = standing(&heights, sx, sz);
            let goal = standing(&heights, gx, gz);

            let found = reach(&grid, start, goal);

            // Heights differ by at most one block, so every cell connects to every other.
            prop_assert!(found.is_some(), "no route from {start} to {goal}");
            let route = found.unwrap_or_default();
            prop_assert_eq!(route.last().copied().or(Some(start)), Some(goal));
            let mut previous = start;
            for cell in route {
                prop_assert!(standable(&grid, cell), "{cell} is not standable");
                let step = cell - previous;
                prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "one horizontal step");
                prop_assert!(step.y.abs() <= 1, "at most one block up or down");
                previous = cell;
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(1..=2_i32, 36),
            (sx, sz, gx, gz) in (0..6_i32, 0..6_i32, 0..6_i32, 0..6_i32),
        ) {
            let start = standing(&heights, sx, sz);
            let goal = standing(&heights, gx, gz);

            let first = reach(&terrain(&heights), start, goal);
            let second = reach(&terrain(&heights), start, goal);

            prop_assert!(first.is_some(), "no route from {start} to {goal}");
            prop_assert_eq!(first, second);
        }
    }

    #[test]
    fn a_goal_ten_steps_away_costs_exactly_ten_expansions() {
        let grid = wide_arena();
        let goal = cell(10, 1, 0);

        let enough = route(&grid, cell(0, 1, 0), |c| c == goal, goal, 10);
        let one_short = route(&grid, cell(0, 1, 0), |c| c == goal, goal, 9);

        assert_eq!(
            enough.map(|r| r.len()),
            Some(10),
            "a straight search wastes none"
        );
        assert_eq!(one_short, None);
    }

    const SIDE: i32 = 8;

    /// A flat `SIDE` by `SIDE` field with three-high pillars on `pillars`, pawns standing at `y = 1`.
    fn field(pillars: &HashSet<(i32, i32)>) -> VoxelGrid {
        let mut grid = arena(0..=SIDE - 1, 0..=SIDE - 1);
        for &(x, z) in pillars {
            for y in 1..=3 {
                grid.mutator().place(cell(x, y, z), 1, None);
            }
        }
        grid
    }

    /// The fewest steps from corner to corner by plain breadth-first search.
    fn fewest_steps(pillars: &HashSet<(i32, i32)>) -> Option<usize> {
        let goal = (SIDE - 1, SIDE - 1);
        let mut seen = HashSet::from([(0, 0)]);
        let mut queue = VecDeque::from([((0, 0), 0)]);
        while let Some(((x, z), steps)) = queue.pop_front() {
            if (x, z) == goal {
                return Some(steps);
            }
            for next in [(x + 1, z), (x - 1, z), (x, z + 1), (x, z - 1)] {
                let inside = (0..SIDE).contains(&next.0) && (0..SIDE).contains(&next.1);
                if inside && !pillars.contains(&next) && seen.insert(next) {
                    queue.push_back((next, steps + 1));
                }
            }
        }
        None
    }

    proptest! {
        #[test]
        fn a_route_is_as_short_as_any_walk(
            pillars in proptest::collection::hash_set((0..SIDE, 0..SIDE), 0..30),
        ) {
            let mut pillars = pillars;
            pillars.remove(&(0, 0));
            pillars.remove(&(SIDE - 1, SIDE - 1));
            let grid = field(&pillars);
            let goal = cell(SIDE - 1, 1, SIDE - 1);

            let found = reach(&grid, cell(0, 1, 0), goal);

            prop_assert_eq!(found.map(|r| r.len()), fewest_steps(&pillars));
        }
    }

    /// Whether a pawn could stand in `c`, asked of the grid cell by cell.
    fn can_stand(grid: &VoxelGrid, c: BlockPos) -> bool {
        grid.is_solid_at(c - BlockPos::Y)
            && !grid.is_solid_at(c)
            && !grid.is_solid_at(c + BlockPos::Y)
            && !grid.is_solid_at(c + BlockPos::Y * 2)
    }

    /// The fewest steps from `start` to `goal` by breadth-first search under the walking rule:
    /// four horizontal steps, one block up (only with air three cells over the cell left) or down.
    fn fewest_steps_between(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<usize> {
        let mut seen = HashSet::from([start]);
        let mut queue = VecDeque::from([(start, 0)]);
        while let Some((at, steps)) = queue.pop_front() {
            if at == goal {
                return Some(steps);
            }
            let can_climb = !grid.is_solid_at(at + BlockPos::Y * 3);
            for side in [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z] {
                for rise in [-1, 0, 1] {
                    let next = at + side + BlockPos::Y * rise;
                    if (rise < 1 || can_climb) && can_stand(grid, next) && seen.insert(next) {
                        queue.push_back((next, steps + 1));
                    }
                }
            }
        }
        None
    }

    proptest! {
        #[test]
        fn routes_over_cliffs_and_lintels_are_valid_and_as_short_as_any_walk(
            heights in proptest::collection::vec(1..=4_i32, 36),
            lintels in proptest::collection::vec(proptest::bool::weighted(0.25), 36),
            (sx, sz, gx, gz) in (0..6_i32, 0..6_i32, 0..6_i32, 0..6_i32),
        ) {
            let mut grid = terrain(&heights);
            for (i, &lintel) in lintels.iter().enumerate() {
                if lintel {
                    let (x, z) = ((i % 6) as i32, (i / 6) as i32);
                    grid.mutator().place(cell(x, heights[i] + 3, z), 1, None);
                }
            }
            let start = standing(&heights, sx, sz);
            let goal = standing(&heights, gx, gz);

            let found = route(&grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET);

            let shortest = fewest_steps_between(&grid, start, goal);
            prop_assert_eq!(found.as_ref().map(Vec::len), shortest);
            let mut previous = start;
            for step_to in found.unwrap_or_default() {
                prop_assert!(standable(&grid, step_to), "{step_to} is not standable");
                let step = step_to - previous;
                prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "one horizontal step");
                prop_assert!(step.y.abs() <= 1, "at most one block up or down");
                previous = step_to;
            }
        }
    }

    #[test]
    fn equal_length_routes_resolve_the_same_way_every_time() {
        let grid = wide_arena();
        let goal = cell(4, 1, 3);

        let routes: Vec<_> = (0..5).map(|_| reach(&grid, cell(0, 1, 0), goal)).collect();

        assert!(routes[0].is_some());
        assert!(routes.iter().all(|r| *r == routes[0]), "{routes:?}");
        assert_eq!(routes[0].as_ref().map(Vec::len), Some(7));
    }
}

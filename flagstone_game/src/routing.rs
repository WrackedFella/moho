//! Walking routes over the voxel ground, for the strategy line's pawns.
//!
//! What a pawn can stand on is a pawn rule, so routing lives here and not in
//! `flagstone_voxel`. It reads the grid through `is_solid_at` only.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Most cells one [`route`] search expands before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below, and the capsule's
/// height of air (the cell and the two above it).
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..3).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// The cell a pawn whose feet are at `feet` stands in: each coordinate floored.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The four horizontal steps, in the order a search tries them.
const STEPS: [BlockPos; 4] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// A cell the search reached, and the node it came from.
struct Node {
    cell: BlockPos,
    parent: Option<usize>,
}

/// The cells to walk, in order, from `start` to the nearest cell satisfying `is_goal`;
/// `start` itself is not in the route, so a start that is a goal gives an empty route.
///
/// A* over standable cells: four horizontal neighbours, each one block up, level or down
/// (a step up also needs the cell four above the current feet to be air), with `toward` as the
/// target of a horizontal Manhattan heuristic (height ignored, so it never overestimates). Ties break on lower cost-so-far, then insertion order, so one
/// grid always gives one route. `None` when no goal is reachable or `budget` expansions pass
/// first. A `start` that is not standable tries the cells one above and one below it.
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
    // Horizontal only: a step also rises or falls a block at the same cost of 1, so counting
    // the vertical offset would overestimate and the search could return a longer route.
    let heuristic = |cell: BlockPos| {
        let away = (cell - toward).abs();
        (away.x + away.z) as u32
    };
    let mut nodes = vec![Node {
        cell: start,
        parent: None,
    }];
    let mut cheapest: HashMap<BlockPos, u32> = HashMap::from([(start, 0)]);
    // Ordered by estimate, then cost so far, then insertion (the node's index).
    let mut open = BinaryHeap::from([Reverse((heuristic(start), 0u32, 0usize))]);
    let mut expanded = 0;

    while let Some(Reverse((_, cost, index))) = open.pop() {
        let cell = nodes[index].cell;
        if cheapest.get(&cell).is_some_and(|&best| best < cost) {
            continue;
        }
        if is_goal(cell) {
            let mut path = Vec::new();
            let mut at = index;
            while let Some(parent) = nodes[at].parent {
                path.push(nodes[at].cell);
                at = parent;
            }
            path.reverse();
            return Some(path);
        }
        expanded += 1;
        if expanded > budget {
            return None;
        }
        for step in STEPS {
            for rise in [0, 1, -1] {
                if rise == 1 && grid.is_solid_at(cell + BlockPos::Y * 3) {
                    continue;
                }
                let next = cell + step + BlockPos::Y * rise;
                let next_cost = cost + 1;
                if cheapest.get(&next).is_some_and(|&best| best <= next_cost)
                    || !standable(grid, next)
                {
                    continue;
                }
                cheapest.insert(next, next_cost);
                nodes.push(Node {
                    cell: next,
                    parent: Some(index),
                });
                open.push(Reverse((
                    next_cost + heuristic(next),
                    next_cost,
                    nodes.len() - 1,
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

    const GROUND: u32 = 1;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Ground blocks at `y = 0` over `xs` and `zs`.
    fn ground(xs: std::ops::Range<i32>, zs: std::ops::Range<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                grid.mutator().place(cell(x, 0, z), GROUND, None);
            }
        }
        grid
    }

    fn place(grid: &mut VoxelGrid, blocks: &[(i32, i32, i32)]) {
        for &(x, y, z) in blocks {
            grid.mutator().place(cell(x, y, z), GROUND, None);
        }
    }

    /// A one-cell-wide strip of ground along x, `0..length`, with a one-block rise from
    /// `rise_at` on.
    fn strip_with_rise(length: i32, rise_at: i32) -> VoxelGrid {
        let mut grid = ground(0..length, 0..1);
        for x in rise_at..length {
            place(&mut grid, &[(x, 1, 0)]);
        }
        grid
    }

    fn to(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |c| c == goal
    }

    fn walk(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, to(goal), goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let standing_at = |blocks: &[(i32, i32, i32)], at: BlockPos| {
            let mut grid = ground(0..4, 0..4);
            place(&mut grid, blocks);
            standable(&grid, at)
        };
        let here = cell(1, 1, 1);

        assert!(
            standing_at(&[], here),
            "ground below and three cells of air"
        );
        assert!(
            standing_at(&[(1, 4, 1)], here),
            "the fourth cell up is no concern of standing"
        );
        assert!(!standing_at(&[(1, 1, 1)], here), "the cell itself is solid");
        assert!(!standing_at(&[(1, 2, 1)], here), "a block at the knees");
        assert!(!standing_at(&[(1, 3, 1)], here), "a block at the head");
        assert!(!standing_at(&[], cell(1, 0, 1)), "inside the ground");
        assert!(
            !standing_at(&[], cell(1, 2, 1)),
            "a cell above air has no ground"
        );
        assert!(
            !standing_at(&[], cell(9, 1, 9)),
            "off the ground there is nothing below"
        );
    }

    #[test]
    fn feet_cell_floors_each_coordinate() {
        assert_eq!(feet_cell(Vec3::new(0.5, 1.0, 0.5)), cell(0, 1, 0));
        assert_eq!(feet_cell(Vec3::new(3.99, 7.01, 2.0)), cell(3, 7, 2));
        assert_eq!(
            feet_cell(Vec3::new(-0.2, -1.5, -3.0)),
            cell(-1, -2, -3),
            "negative coordinates floor away from zero"
        );
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = ground(0..8, 0..5);

        let along_x = walk(&grid, cell(0, 1, 2), cell(5, 1, 2)).expect("open ground");
        let along_z = walk(&grid, cell(3, 1, 4), cell(3, 1, 0)).expect("open ground");

        assert_eq!(
            along_x,
            [
                cell(1, 1, 2),
                cell(2, 1, 2),
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2)
            ]
        );
        assert_eq!(
            along_z,
            [cell(3, 1, 3), cell(3, 1, 2), cell(3, 1, 1), cell(3, 1, 0)]
        );
    }

    #[test]
    fn a_start_that_is_a_goal_needs_no_waypoints() {
        let grid = ground(0..4, 0..4);

        let path = walk(&grid, cell(2, 1, 2), cell(2, 1, 2));

        assert_eq!(path, Some(Vec::new()));
    }

    #[test]
    fn the_nearest_goal_is_the_one_reached() {
        let grid = ground(0..12, 0..1);
        let goals = [cell(3, 1, 0), cell(9, 1, 0)];

        let path = route(
            &grid,
            cell(0, 1, 0),
            |c| goals.contains(&c),
            cell(9, 1, 0),
            ROUTE_NODE_BUDGET,
        )
        .expect("both goals are open");

        assert_eq!(path.last(), Some(&cell(3, 1, 0)), "{path:?}");
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = strip_with_rise(12, 6);
        let low = cell(0, 1, 0);
        let high = cell(10, 2, 0);
        let up: Vec<BlockPos> = (1..=5)
            .map(|x| cell(x, 1, 0))
            .chain((6..=10).map(|x| cell(x, 2, 0)))
            .collect();
        let down: Vec<BlockPos> = (6..=9)
            .rev()
            .map(|x| cell(x, 2, 0))
            .chain((0..=5).rev().map(|x| cell(x, 1, 0)))
            .collect();

        let climbing = walk(&grid, low, high);
        let descending = walk(&grid, high, low);

        assert_eq!(climbing, Some(up));
        assert_eq!(descending, Some(down));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut one_high = ground(0..9, 0..1);
        place(&mut one_high, &[(4, 1, 0)]);
        let mut two_high = ground(0..9, 0..1);
        place(&mut two_high, &[(4, 1, 0), (4, 2, 0)]);
        let (start, goal) = (cell(0, 1, 0), cell(8, 1, 0));

        let over_the_bump = walk(&one_high, start, goal);
        let over_the_wall = walk(&two_high, start, goal);

        assert_eq!(over_the_bump.map(|path| path.len()), Some(8));
        assert_eq!(over_the_wall, None, "a two-block step is not walkable");
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut ceiling = strip_with_rise(12, 6);
        place(&mut ceiling, &[(5, 4, 0)]);
        let open = strip_with_rise(12, 6);
        let (low, high) = (cell(0, 1, 0), cell(10, 2, 0));

        let under_the_ceiling = walk(&ceiling, low, high);
        let in_the_open = walk(&open, low, high);

        assert!(in_the_open.is_some(), "setup: the rise is climbable");
        assert_eq!(
            under_the_ceiling, None,
            "no fourth cell of air above the foot of the rise"
        );
    }

    #[test]
    fn descending_needs_no_extra_headroom() {
        let mut grid = strip_with_rise(12, 6);
        place(&mut grid, &[(6, 5, 0)]);
        let (low, high) = (cell(0, 1, 0), cell(10, 2, 0));

        let descending = walk(&grid, high, low);

        assert!(
            descending.is_some(),
            "the fourth cell matters only going up"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let walls = [
            (3, 1, 4),
            (3, 2, 4),
            (5, 1, 4),
            (5, 2, 4),
            (4, 1, 3),
            (4, 2, 3),
            (4, 1, 5),
            (4, 2, 5),
        ];
        let mut enclosed = ground(0..9, 0..9);
        place(&mut enclosed, &walls);
        let mut gap = ground(0..9, 0..9);
        place(&mut gap, &walls[..6]);
        let (start, goal) = (cell(0, 1, 0), cell(4, 1, 4));

        let closed = walk(&enclosed, start, goal);
        let open = walk(&gap, start, goal);

        assert_eq!(closed, None);
        assert!(open.is_some(), "setup: one open side lets the pawn in");
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = ground(0..40, 0..1);
        let (start, goal) = (cell(0, 1, 0), cell(30, 1, 0));
        let off_the_ground = cell(500, 1, 500);

        let starved = route(&grid, start, to(goal), goal, 10);
        let fed = route(&grid, start, to(goal), goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "thirty cells away is past ten expansions");
        assert_eq!(fed.map(|path| path.len()), Some(30));
        let wide = ground(0..100, 0..100);
        assert_eq!(
            route(
                &wide,
                start,
                to(off_the_ground),
                off_the_ground,
                ROUTE_NODE_BUDGET
            ),
            None,
            "an unreachable goal ends at the budget"
        );
    }

    #[test]
    fn a_search_that_needs_exactly_the_budget_succeeds_with_it_and_fails_one_short() {
        let grid = ground(0..40, 0..1);
        let (start, goal) = (cell(0, 1, 0), cell(30, 1, 0));

        let exact = route(&grid, start, to(goal), goal, 30);
        let one_short = route(&grid, start, to(goal), goal, 29);

        assert_eq!(exact.map(|path| path.len()), Some(30), "30 expansions");
        assert_eq!(one_short, None);
    }

    #[test]
    fn a_route_around_a_wall_is_the_shortest_and_ties_break_the_same_way_each_time() {
        let mut grid = ground(0..7, 0..5);
        place(
            &mut grid,
            &[
                (2, 1, 2),
                (2, 2, 2),
                (3, 1, 2),
                (3, 2, 2),
                (4, 1, 2),
                (4, 2, 2),
            ],
        );
        let (start, goal) = (cell(3, 1, 0), cell(3, 1, 4));

        let path = walk(&grid, start, goal).expect("open either side of the wall");

        assert_eq!(path.len(), 2 + 2 + 4, "two across, four along, two back");
        assert_eq!(path.last(), Some(&goal));
        assert_eq!(
            path,
            [
                cell(3, 1, 1),
                cell(4, 1, 1),
                cell(5, 1, 1),
                cell(5, 1, 2),
                cell(5, 1, 3),
                cell(4, 1, 3),
                cell(3, 1, 3),
                cell(3, 1, 4)
            ]
        );
    }

    #[test]
    fn a_route_through_a_far_gap_in_a_long_wall_is_as_short_as_the_gap_allows() {
        let mut grid = ground(0..12, 0..8);
        let wall: Vec<(i32, i32, i32)> = (1..=9).flat_map(|x| [(x, 1, 3), (x, 2, 3)]).collect();
        place(&mut grid, &wall);
        let (start, goal) = (cell(2, 1, 0), cell(6, 1, 6));

        let path = walk(&grid, start, goal).expect("gaps at x = 0 and x = 10");

        assert_eq!(path.len(), 2 + 6 + 6, "through the near gap: {path:?}");
        assert!(path.contains(&cell(0, 1, 3)), "{path:?}");
    }

    #[test]
    fn a_route_across_open_ground_with_a_dead_end_pocket_is_the_shortest() {
        let mut grid = ground(0..10, 0..10);
        let mut blocks = Vec::new();
        for z in 2..=7 {
            blocks.push((5, 1, z));
            blocks.push((5, 2, z));
        }
        for x in 1..=5 {
            blocks.push((x, 1, 7));
            blocks.push((x, 2, 7));
        }
        place(&mut grid, &blocks);
        let (start, goal) = (cell(2, 1, 4), cell(8, 1, 4));

        let path = walk(&grid, start, goal).expect("round the open end");

        assert_eq!(
            path.len(),
            6 + 2 * 3,
            "round the low end of the wall: {path:?}"
        );
    }

    #[test]
    fn a_route_behind_a_u_shaped_trap_does_not_go_into_it() {
        let mut grid = ground(0..9, 0..9);
        let mut trap = Vec::new();
        for x in 2..=6 {
            trap.push((x, 1, 5));
            trap.push((x, 2, 5));
        }
        for z in 3..=5 {
            for x in [2, 6] {
                trap.push((x, 1, z));
                trap.push((x, 2, z));
            }
        }
        place(&mut grid, &trap);
        let (start, goal) = (cell(4, 1, 4), cell(4, 1, 7));

        let path = walk(&grid, start, goal).expect("out of the pocket and round");

        assert_eq!(
            path.len(),
            13,
            "out by the open side, round, and back in line"
        );
        assert_eq!(path.last(), Some(&goal));
    }

    #[test]
    fn a_start_that_is_not_standable_tries_the_cells_above_and_below() {
        let grid = ground(0..8, 0..1);
        let goal = cell(5, 1, 0);

        let from_inside_the_ground = walk(&grid, cell(1, 0, 0), goal);
        let from_a_cell_up = walk(&grid, cell(1, 2, 0), goal);
        let from_far_up = walk(&grid, cell(1, 5, 0), goal);

        assert_eq!(
            from_inside_the_ground.and_then(|p| p.last().copied()),
            Some(goal)
        );
        assert_eq!(from_a_cell_up.and_then(|p| p.last().copied()), Some(goal));
        assert_eq!(from_far_up, None, "only one cell either way");
    }

    /// Ground at `y = 0` over 8 by 8 columns, with one extra block on each column `bumps`
    /// marks. Blocks go in column order, or reversed.
    fn bumpy_grid(bumps: &[bool], reversed: bool) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        let mut columns: Vec<(i32, i32)> =
            (0..8).flat_map(|x| (0..8).map(move |z| (x, z))).collect();
        if reversed {
            columns.reverse();
        }
        for (x, z) in columns {
            grid.mutator().place(cell(x, 0, z), GROUND, None);
            if bumps[(x * 8 + z) as usize] {
                grid.mutator().place(cell(x, 1, z), GROUND, None);
            }
        }
        grid
    }

    fn standing_cell(bumps: &[bool], x: i32, z: i32) -> BlockPos {
        cell(x, 1 + i32::from(bumps[(x * 8 + z) as usize]), z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            bumps in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8i32, 0..8i32, 0..8i32, 0..8i32),
        ) {
            let grid = bumpy_grid(&bumps, false);
            let start = standing_cell(&bumps, sx, sz);
            let goal = standing_cell(&bumps, gx, gz);

            let path = walk(&grid, start, goal);

            let path = path.expect("heights differ by at most one and nothing is overhead");
            prop_assert_eq!(path.last().copied().unwrap_or(start), goal);
            prop_assert_eq!(path.len() as i32, (sx - gx).abs() + (sz - gz).abs());
            let mut previous = start;
            for step in path {
                prop_assert!(standable(&grid, step), "{step} is not standable");
                let across = (step.x - previous.x).abs() + (step.z - previous.z).abs();
                prop_assert_eq!(across, 1, "{} to {} is not one horizontal step", previous, step);
                prop_assert!((step.y - previous.y).abs() <= 1, "{} to {} is not one block", previous, step);
                if step.y > previous.y {
                    prop_assert!(
                        !grid.is_solid_at(previous + BlockPos::new(0, 3, 0)),
                        "climbing from {} has no fourth cell of air",
                        previous
                    );
                }
                previous = step;
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            bumps in proptest::collection::vec(any::<bool>(), 64),
            (sx, sz, gx, gz) in (0..8i32, 0..8i32, 0..8i32, 0..8i32),
        ) {
            let forward = bumpy_grid(&bumps, false);
            let backward = bumpy_grid(&bumps, true);
            let start = standing_cell(&bumps, sx, sz);
            let goal = standing_cell(&bumps, gx, gz);

            let first = walk(&forward, start, goal);
            let again = walk(&forward, start, goal);
            let rebuilt = walk(&backward, start, goal);

            prop_assert!(first.is_some(), "setup: the goal is reachable");
            prop_assert_eq!(&first, &again);
            prop_assert_eq!(&first, &rebuilt);
        }

        #[test]
        fn a_route_is_as_short_as_a_breadth_first_search_finds(
            heights in proptest::collection::vec(0..4i32, 64),
            (sx, sz, gx, gz) in (0..8i32, 0..8i32, 0..8i32, 0..8i32),
        ) {
            let mut grid = ground(0..8, 0..8);
            for x in 0..8 {
                for z in 0..8 {
                    for y in 1..=heights[(x * 8 + z) as usize] {
                        place(&mut grid, &[(x, y, z)]);
                    }
                }
            }
            let on_top = |x: i32, z: i32| cell(x, 1 + heights[(x * 8 + z) as usize], z);
            let (start, goal) = (on_top(sx, sz), on_top(gx, gz));

            let found = walk(&grid, start, goal).map(|path| path.len());

            prop_assert_eq!(found, shortest_by_breadth_first(&grid, start, goal));
        }
    }

    #[test]
    fn a_route_over_scattered_steps_is_the_shortest_the_flood_finds() {
        let mut grid = ground(0..8, 0..8);
        let stacks = [
            (1, 1, 2),
            (1, 2, 1),
            (2, 0, 1),
            (2, 3, 1),
            (2, 4, 1),
            (3, 0, 1),
            (3, 1, 2),
            (3, 2, 2),
            (3, 4, 1),
            (4, 3, 2),
            (5, 0, 1),
            (5, 2, 2),
            (6, 0, 1),
            (6, 1, 2),
        ];
        let mut height = HashMap::new();
        for (x, z, blocks) in stacks {
            height.insert((x, z), blocks);
            for y in 1..=blocks {
                place(&mut grid, &[(x, y, z)]);
            }
        }
        let on_top = |x: i32, z: i32| cell(x, 1 + height.get(&(x, z)).copied().unwrap_or(0), z);
        let (start, goal) = (on_top(6, 2), on_top(1, 1));

        let path = walk(&grid, start, goal).expect("steps of at most one block");

        assert_eq!(shortest_by_breadth_first(&grid, start, goal), Some(10));
        assert_eq!(path.len(), 10, "{path:?}");
    }

    #[test]
    fn a_route_that_climbs_late_beats_one_that_climbs_early() {
        let mut grid = ground(0..8, 0..8);
        let stacks = |x: i32, z: i32| match (x, z) {
            (1..=5, 0 | 4) => [1, 2, 3, 3, 3][(x - 1) as usize],
            (5, 1..=3) => 3,
            _ => 0,
        };
        for x in 0..8 {
            for z in 0..8 {
                for y in 1..=stacks(x, z) {
                    place(&mut grid, &[(x, y, z)]);
                }
            }
        }
        let (start, goal) = (cell(0, 1, 0), cell(4, 4, 4));

        let path = walk(&grid, start, goal).expect("up the open column and along the far row");

        assert_eq!(shortest_by_breadth_first(&grid, start, goal), Some(8));
        assert_eq!(path.len(), 8, "{path:?}");
    }

    /// The fewest steps from `start` to `goal` under the same walking rules, by flooding outward.
    fn shortest_by_breadth_first(
        grid: &VoxelGrid,
        start: BlockPos,
        goal: BlockPos,
    ) -> Option<usize> {
        let mut seen = HashMap::from([(start, 0usize)]);
        let mut queue = std::collections::VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            let steps = seen[&at];
            if at == goal {
                return Some(steps);
            }
            for step in STEPS {
                for rise in [-1, 0, 1] {
                    if rise == 1 && grid.is_solid_at(at + BlockPos::Y * 3) {
                        continue;
                    }
                    let next = at + step + BlockPos::Y * rise;
                    if standable(grid, next) && !seen.contains_key(&next) {
                        seen.insert(next, steps + 1);
                        queue.push_back(next);
                    }
                }
            }
        }
        None
    }
}

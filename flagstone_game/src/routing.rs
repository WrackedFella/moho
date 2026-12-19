//! Routing a pawn over the voxel ground: which cells it can stand on and the cell path between
//! two of them. Strategy-line domain code, since what a pawn can stand on is a pawn rule.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Cells a search may expand before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: ground below (`cell - Y` is solid) and
/// three cells of air from the feet up, the capsule being 2.3 m tall.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..3).all(|up| !grid.is_solid_at(cell + BlockPos::new(0, up, 0)))
}

/// The cell holding a pawn's feet.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The Manhattan distance between two cells.
pub fn manhattan(a: BlockPos, b: BlockPos) -> u32 {
    (a - b).abs().element_sum().unsigned_abs()
}

/// The Manhattan distance between two cells ignoring height. A move changes it by at most one,
/// as a step up or down does, so it never overestimates the number of moves between them.
pub fn flat_distance(a: BlockPos, b: BlockPos) -> u32 {
    manhattan(a.with_y(0), b.with_y(0))
}

/// The four horizontal moves, in the order a search tries them.
const HORIZONTAL: [BlockPos; 4] = [
    BlockPos::new(1, 0, 0),
    BlockPos::new(-1, 0, 0),
    BlockPos::new(0, 0, 1),
    BlockPos::new(0, 0, -1),
];

/// The standable cells one step from `from`: level, one block up (with a fourth cell of air
/// above the current feet) or one block down.
fn neighbours(grid: &VoxelGrid, from: BlockPos) -> impl Iterator<Item = BlockPos> {
    let headroom = !grid.is_solid_at(from + BlockPos::new(0, 3, 0));
    HORIZONTAL.into_iter().flat_map(move |step| {
        [0, 1, -1].into_iter().filter_map(move |rise| {
            let to = from + step + BlockPos::new(0, rise, 0);
            ((rise != 1 || headroom) && standable(grid, to)).then_some(to)
        })
    })
}

/// The cheapest path of standable cells from `start` to the first cell `is_goal` accepts,
/// both ends included, or `None` when there is none within `budget` expansions.
///
/// A* over standable cells with four horizontal neighbours, each one block up, level or one
/// block down; a step up also needs a fourth cell of air above the current feet. The
/// heuristic is the horizontal Manhattan distance to `toward`, which never overestimates, so
/// the route is a shortest one. Ties break on (f, g, insertion order), so
/// one grid always gives one route. A `start` that is not standable tries the cell above and
/// the cell below before giving up, and the route begins at the one that works.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    route_with(
        grid,
        start,
        is_goal,
        |cell| flat_distance(cell, toward),
        budget,
    )
}

/// [`route`] with the caller's own heuristic: it must never exceed the true remaining cost to
/// the nearest goal (one move changes the height by at most one, so [`manhattan`] is too
/// large), or the path found may not be the cheapest.
pub fn route_with(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    heuristic: impl Fn(BlockPos) -> u32,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|cell| standable(grid, *cell))?;
    let mut best: HashMap<BlockPos, (u32, Option<BlockPos>)> = HashMap::new();
    let mut open = BinaryHeap::new();
    let mut inserted = 0_u64;
    best.insert(start, (0, None));
    open.push(Reverse((
        heuristic(start),
        0_u32,
        inserted,
        start.to_array(),
    )));
    let mut closed: HashSet<BlockPos> = HashSet::new();
    let mut expansions = 0;

    while let Some(Reverse((_, cost, _, at))) = open.pop() {
        let at = BlockPos::from_array(at);
        if !closed.insert(at) {
            continue;
        }
        if is_goal(at) {
            return Some(path_to(&best, at));
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        for next in neighbours(grid, at) {
            let next_cost = cost + 1;
            if best
                .get(&next)
                .is_some_and(|(known, _)| *known <= next_cost)
            {
                continue;
            }
            best.insert(next, (next_cost, Some(at)));
            inserted += 1;
            open.push(Reverse((
                next_cost + heuristic(next),
                next_cost,
                inserted,
                next.to_array(),
            )));
        }
    }
    None
}

fn path_to(best: &HashMap<BlockPos, (u32, Option<BlockPos>)>, goal: BlockPos) -> Vec<BlockPos> {
    let mut path = vec![goal];
    let mut at = goal;
    while let Some((_, Some(previous))) = best.get(&at) {
        path.push(*previous);
        at = *previous;
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashSet;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    /// Solid ground one block thick at `y = 0` over `0..width` by `0..depth`: its standing
    /// cells are at `y = 1`.
    fn ground(width: i32, depth: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..width {
            for z in 0..depth {
                place(&mut grid, x, 0, z);
            }
        }
        grid
    }

    fn find(
        grid: &VoxelGrid,
        start: BlockPos,
        goal: BlockPos,
        budget: usize,
    ) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, budget)
    }

    fn row(xs: std::ops::RangeInclusive<i32>, y: i32, z: i32) -> Vec<BlockPos> {
        xs.map(|x| cell(x, y, z)).collect()
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let stand = cell(1, 1, 1);
        let on_ground = ground(3, 3);
        assert!(standable(&on_ground, stand), "ground below, air above");
        assert!(
            !standable(&on_ground, cell(1, 2, 1)),
            "a cell in the air has no ground below"
        );
        assert!(
            !standable(&on_ground, cell(8, 1, 8)),
            "a cell past the edge has no ground below"
        );
        assert!(
            !standable(&on_ground, cell(1, 0, 1)),
            "a cell inside the ground is not air"
        );

        for blocked in 0..3 {
            let mut grid = ground(3, 3);
            place(&mut grid, 1, 1 + blocked, 1);
            assert!(
                !standable(&grid, stand),
                "a block {blocked} cells above the feet leaves too little air"
            );
        }
        let mut grid = ground(3, 3);
        place(&mut grid, 1, 4, 1);
        assert!(
            standable(&grid, stand),
            "a block four cells up is above the capsule"
        );
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(1.5, 1.0, 2.5)), cell(1, 1, 2));
        assert_eq!(feet_cell(Vec3::new(1.999, 3.0, 0.0)), cell(1, 3, 0));
        assert_eq!(feet_cell(Vec3::new(-0.2, 0.0, -1.0)), cell(-1, 0, -1));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = ground(8, 3);

        let path = find(&grid, cell(0, 1, 1), cell(5, 1, 1), ROUTE_NODE_BUDGET);

        assert_eq!(path, Some(row(0..=5, 1, 1)));
    }

    #[test]
    fn a_route_to_the_start_is_the_start_alone() {
        let grid = ground(3, 3);

        let path = find(&grid, cell(1, 1, 1), cell(1, 1, 1), ROUTE_NODE_BUDGET);

        assert_eq!(path, Some(vec![cell(1, 1, 1)]));
    }

    /// Ground over `0..9` by `0..3` with a one-block plateau over `x` in `3..=5`.
    fn ground_with_a_plateau() -> VoxelGrid {
        let mut grid = ground(9, 3);
        for x in 3..=5 {
            for z in 0..3 {
                place(&mut grid, x, 1, z);
            }
        }
        grid
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = ground_with_a_plateau();
        let mut expected = row(0..=2, 1, 1);
        expected.extend(row(3..=5, 2, 1));
        expected.extend(row(6..=8, 1, 1));

        let over = find(&grid, cell(0, 1, 1), cell(8, 1, 1), ROUTE_NODE_BUDGET);
        let back = find(&grid, cell(8, 1, 1), cell(0, 1, 1), ROUTE_NODE_BUDGET);

        assert_eq!(over.as_ref(), Some(&expected));
        expected.reverse();
        assert_eq!(back.as_ref(), Some(&expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = ground(7, 3);
        for z in 0..3 {
            place(&mut grid, 3, 1, z);
            place(&mut grid, 3, 2, z);
        }

        let path = find(&grid, cell(0, 1, 1), cell(6, 1, 1), ROUTE_NODE_BUDGET);

        assert_eq!(path, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let open = ground_with_a_plateau();
        let mut low_ceiling = ground_with_a_plateau();
        for z in 0..3 {
            place(&mut low_ceiling, 2, 4, z);
        }
        let start = cell(0, 1, 1);
        let goal = cell(8, 1, 1);

        let without = find(&open, start, goal, ROUTE_NODE_BUDGET);
        let with = find(&low_ceiling, start, goal, ROUTE_NODE_BUDGET);

        assert!(without.is_some(), "the rise is climbable with room above");
        assert_eq!(
            with, None,
            "a block four cells above the foot of the rise stops the climb"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let goal = cell(3, 1, 3);
        let open = ground(7, 7);
        let mut walled = ground(7, 7);
        for (x, z) in [(2, 3), (4, 3), (3, 2), (3, 4)] {
            place(&mut walled, x, 1, z);
            place(&mut walled, x, 2, z);
        }

        let reachable = find(&open, cell(0, 1, 0), goal, ROUTE_NODE_BUDGET);
        let enclosed = find(&walled, cell(0, 1, 0), goal, ROUTE_NODE_BUDGET);

        assert!(
            reachable.is_some(),
            "the goal is reachable without the walls"
        );
        assert_eq!(enclosed, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = ground(60, 1);
        let start = cell(0, 1, 0);
        let goal = cell(50, 1, 0);

        let starved = find(&grid, start, goal, 10);
        let funded = find(&grid, start, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None);
        assert_eq!(funded, Some(row(0..=50, 1, 0)));
    }

    #[test]
    fn a_start_one_cell_off_the_ground_is_corrected() {
        let grid = ground(5, 1);
        let goal = cell(3, 1, 0);

        let above = find(&grid, cell(0, 2, 0), goal, ROUTE_NODE_BUDGET);
        let below = find(&grid, cell(0, 0, 0), goal, ROUTE_NODE_BUDGET);
        let too_far_above = find(&grid, cell(0, 3, 0), goal, ROUTE_NODE_BUDGET);

        assert_eq!(above, Some(row(0..=3, 1, 0)));
        assert_eq!(below, Some(row(0..=3, 1, 0)));
        assert_eq!(too_far_above, None);
    }

    #[test]
    fn equal_routes_are_broken_by_the_order_cells_were_found_in() {
        let grid = ground(8, 8);

        let path = find(&grid, cell(1, 1, 1), cell(4, 1, 3), ROUTE_NODE_BUDGET);

        let mut expected = row(1..=4, 1, 1);
        expected.extend([cell(4, 1, 2), cell(4, 1, 3)]);
        assert_eq!(
            path,
            Some(expected),
            "along x first, as the moves are tried"
        );
    }

    #[test]
    fn manhattan_sums_the_absolute_axis_differences() {
        let a = cell(1, 2, 3);
        let b = cell(4, -2, 7);

        assert_eq!(manhattan(a, b), 11);
        assert_eq!(manhattan(b, a), 11);
        assert_eq!(manhattan(a, a), 0);
    }

    #[test]
    fn a_long_search_across_open_ground_fits_the_budget_only_with_a_goal_directed_heuristic() {
        let grid = ground(70, 101);
        let start = cell(0, 1, 50);
        let goal = cell(60, 1, 50);

        let path = find(&grid, start, goal, 400);

        assert_eq!(path, Some(row(0..=60, 1, 50)));
    }

    /// Columns `5 x 5` of solid ground `height + 1` blocks tall, `heights` in `x`-major order.
    fn hills(heights: &[i32]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (index, height) in heights.iter().enumerate() {
            let (x, z) = (index as i32 / 5, index as i32 % 5);
            for y in 0..=*height {
                place(&mut grid, x, y, z);
            }
        }
        grid
    }

    fn top(heights: &[i32], (x, z): (i32, i32)) -> BlockPos {
        cell(x, heights[(x * 5 + z) as usize] + 1, z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(0i32..=2, 25),
            from in (0i32..5, 0i32..5),
            to in (0i32..5, 0i32..5),
        ) {
            let grid = hills(&heights);
            let (start, goal) = (top(&heights, from), top(&heights, to));

            let path = find(&grid, start, goal, ROUTE_NODE_BUDGET);

            if let Some(path) = path {
                prop_assert_eq!(path.first(), Some(&start));
                prop_assert_eq!(path.last(), Some(&goal));
                let distinct: HashSet<BlockPos> = path.iter().copied().collect();
                prop_assert_eq!(distinct.len(), path.len(), "a cell repeats");
                for c in &path {
                    prop_assert!(standable(&grid, *c), "{c} is not standable");
                }
                for pair in path.windows(2) {
                    let step = pair[1] - pair[0];
                    prop_assert_eq!(step.x.abs() + step.z.abs(), 1, "{:?}", pair);
                    prop_assert!(step.y.abs() <= 1, "{:?}", pair);
                    if step.y == 1 {
                        prop_assert!(
                            !grid.is_solid_at(pair[0] + BlockPos::new(0, 3, 0)),
                            "a climb from {} has no fourth cell of air", pair[0]
                        );
                    }
                }
            }
        }

        #[test]
        fn level_ground_always_has_a_route_of_the_manhattan_length(
            height in 0i32..=2,
            from in (0i32..5, 0i32..5),
            to in (0i32..5, 0i32..5),
        ) {
            let heights = vec![height; 25];
            let grid = hills(&heights);
            let (start, goal) = (top(&heights, from), top(&heights, to));

            let path = find(&grid, start, goal, ROUTE_NODE_BUDGET);

            let steps = (from.0 - to.0).abs() + (from.1 - to.1).abs();
            let path = path.expect("level ground connects every pair of cells");
            prop_assert_eq!(path.len() as i32, steps + 1);
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(0i32..=2, 25),
            from in (0i32..5, 0i32..5),
            to in (0i32..5, 0i32..5),
        ) {
            let grid = hills(&heights);
            let (start, goal) = (top(&heights, from), top(&heights, to));

            let first = find(&grid, start, goal, ROUTE_NODE_BUDGET);
            let second = find(&grid, start, goal, ROUTE_NODE_BUDGET);

            prop_assert_eq!(first, second);
        }

        #[test]
        fn a_route_over_hills_is_as_short_as_a_plain_breadth_first_search_finds(
            heights in proptest::collection::vec(0i32..=3, 25),
            from in (0i32..5, 0i32..5),
            to in (0i32..5, 0i32..5),
        ) {
            let grid = hills(&heights);
            let (start, goal) = (top(&heights, from), top(&heights, to));

            let path = find(&grid, start, goal, ROUTE_NODE_BUDGET);

            prop_assert_eq!(
                path.map(|p| p.len()),
                shortest_len(&grid, start, goal),
                "{:?} from {:?} to {:?}", heights, from, to
            );
        }
    }

    /// The number of cells on a shortest path, by breadth-first search over the same moves.
    fn shortest_len(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<usize> {
        let mut seen = HashSet::from([start]);
        let mut frontier = vec![start];
        let mut cells = 1;
        while !frontier.is_empty() {
            if frontier.contains(&goal) {
                return Some(cells);
            }
            let mut next_frontier = Vec::new();
            for at in frontier {
                for next in neighbours(grid, at) {
                    if seen.insert(next) {
                        next_frontier.push(next);
                    }
                }
            }
            frontier = next_frontier;
            cells += 1;
        }
        None
    }

    /// Ground whose column `(x, z)` is `heights[x][z]` blocks tall.
    fn terrain(heights: &[[i32; 8]; 8]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for (x, column) in heights.iter().enumerate() {
            for (z, height) in column.iter().enumerate() {
                for y in 0..*height {
                    place(&mut grid, x as i32, y, z as i32);
                }
            }
        }
        grid
    }

    #[test]
    fn flat_distance_ignores_height() {
        assert_eq!(flat_distance(cell(1, 5, 2), cell(4, -3, -2)), 7);
        assert_eq!(flat_distance(cell(4, -3, -2), cell(1, 5, 2)), 7);
        assert_eq!(flat_distance(cell(1, 0, 2), cell(1, 9, 2)), 0);
    }

    #[test]
    fn a_route_up_stepped_ground_is_as_short_as_the_shortest() {
        // A rise of several steps changes the Manhattan distance by two per step, so a
        // heuristic that counts the vertical axis overestimates and settles for a longer way.
        let heights = [
            [1, 1, 1, 1, 1, 1, 2, 3],
            [1, 1, 1, 1, 2, 2, 3, 3],
            [2, 2, 2, 1, 3, 4, 4, 4],
            [1, 2, 1, 2, 4, 5, 5, 5],
            [2, 3, 2, 3, 3, 4, 5, 6],
            [3, 3, 4, 4, 5, 5, 6, 7],
            [2, 3, 5, 4, 4, 4, 4, 5],
            [2, 4, 6, 5, 6, 5, 6, 7],
        ];
        let grid = terrain(&heights);
        let (start, goal) = (cell(0, 1, 3), cell(7, 6, 4));

        let path = find(&grid, start, goal, ROUTE_NODE_BUDGET);

        assert_eq!(shortest_len(&grid, start, goal), Some(9));
        assert_eq!(path.map(|p| p.len()), Some(9));
    }

    #[test]
    fn a_second_stepped_route_is_as_short_as_the_shortest() {
        let heights = [
            [1, 1, 1, 1, 1, 1, 1, 2],
            [2, 3, 3, 1, 2, 3, 3, 3],
            [3, 2, 4, 3, 4, 3, 4, 3],
            [2, 2, 2, 3, 4, 4, 3, 2],
            [3, 3, 2, 4, 5, 4, 5, 3],
            [4, 5, 5, 4, 6, 4, 6, 5],
            [5, 6, 6, 4, 5, 4, 5, 4],
            [6, 6, 7, 5, 6, 4, 4, 3],
        ];
        let grid = terrain(&heights);
        let (start, goal) = (cell(0, 1, 6), cell(6, 5, 0));

        let path = find(&grid, start, goal, ROUTE_NODE_BUDGET);

        assert_eq!(shortest_len(&grid, start, goal), Some(13));
        assert_eq!(path.map(|p| p.len()), Some(13));
    }
}

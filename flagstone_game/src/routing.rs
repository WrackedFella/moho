//! Walking routes over the voxel ground: what a pawn can stand on and how it gets from one
//! cell to another.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions one search may make before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// The four horizontal neighbours, in the order the search tries them.
const NEIGHBOURS: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// How far from `toward` a goal cell may lie, horizontally, in the stand cells jobs ask for.
/// The heuristic discounts it so it never overestimates the way to the nearest goal.
const GOAL_SLACK: i32 = 2;

/// Whether a pawn can stand with its feet in `cell`: ground below and three cells of air from
/// the feet up (the capsule is 2.3 m tall).
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && !grid.is_solid_at(cell)
        && !grid.is_solid_at(cell + BlockPos::Y)
        && !grid.is_solid_at(cell + BlockPos::Y * 2)
}

/// The cell a pawn whose feet are at `feet` stands in.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

/// The standable cells a walker at `cell` can step to: level, one up (with a fourth cell of
/// air above the current feet) or one down.
fn steps(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    NEIGHBOURS.into_iter().filter_map(move |(dx, dz)| {
        let level = cell + BlockPos::new(dx, 0, dz);
        if standable(grid, level) {
            return Some(level);
        }
        let up = level + BlockPos::Y;
        if standable(grid, up) && !grid.is_solid_at(cell + BlockPos::Y * 3) {
            return Some(up);
        }
        let down = level - BlockPos::Y;
        (standable(grid, down) && !grid.is_solid_at(level + BlockPos::Y * 2)).then_some(down)
    })
}

/// A start the pawn is not exactly standing on (a slope) is read as the cell above or below.
fn standing_cell(grid: &VoxelGrid, start: BlockPos) -> Option<BlockPos> {
    [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&cell| standable(grid, cell))
}

fn estimate(cell: BlockPos, toward: BlockPos) -> i32 {
    ((cell.x - toward.x).abs() + (cell.z - toward.z).abs() - GOAL_SLACK).max(0)
}

/// The cells to walk through from `start` to the nearest cell satisfying `is_goal`, `start`
/// itself not included, or `None` when no goal is reachable within `budget` expansions.
/// `toward` steers the search; it does not have to satisfy `is_goal`.
///
/// A* over standable cells with four horizontal neighbours and steps of one block up or
/// down. Ties break on cost so far, then on the order cells were found in, so the same grid
/// always gives the same route. A start that is not standable is read as the standable cell
/// directly above or below it.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = standing_cell(grid, start)?;
    let mut open = BinaryHeap::new();
    let mut cost: HashMap<BlockPos, i32> = HashMap::from([(start, 0)]);
    let mut came_from: HashMap<BlockPos, BlockPos> = HashMap::new();
    let mut closed: HashSet<BlockPos> = HashSet::new();
    let mut found = 0u32;
    let mut expansions = 0usize;
    let mut cells = vec![start];
    open.push(Reverse((estimate(start, toward), 0, found, 0usize)));

    while let Some(Reverse((_, g, _, index))) = open.pop() {
        let cell = cells[index];
        if !closed.insert(cell) {
            continue;
        }
        if expansions >= budget {
            return None;
        }
        expansions += 1;
        if is_goal(cell) {
            let mut path = vec![cell];
            while let Some(&before) = came_from.get(path.last()?) {
                path.push(before);
            }
            path.pop();
            path.reverse();
            return Some(path);
        }
        for next in steps(grid, cell) {
            let next_cost = g + 1;
            if closed.contains(&next) || cost.get(&next).is_some_and(|&known| known <= next_cost) {
                continue;
            }
            cost.insert(next, next_cost);
            came_from.insert(next, cell);
            found += 1;
            cells.push(next);
            open.push(Reverse((
                next_cost + estimate(next, toward),
                next_cost,
                found,
                cells.len() - 1,
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const SIDE: i32 = 20;

    fn at(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    /// Ground of four blocks over `SIDE` x `SIDE`: its walking surface is the cells at y = 4.
    fn platform() -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        grid.mutator()
            .fill_region(at(0, 0, 0), at(SIDE - 1, 3, SIDE - 1), 0);
        grid
    }

    fn fill(grid: &mut VoxelGrid, min: BlockPos, max: BlockPos) {
        grid.mutator().fill_region(min, max, 1);
    }

    /// The route read as the cells walked, `start` first, whether or not the route repeats it.
    fn walked(start: BlockPos, route: &[BlockPos]) -> Vec<BlockPos> {
        let rest = route.strip_prefix(&[start]).unwrap_or(route);
        std::iter::once(start).chain(rest.iter().copied()).collect()
    }

    fn goal_at(goal: BlockPos) -> impl Fn(BlockPos) -> bool {
        move |cell| cell == goal
    }

    fn route_to(
        grid: &VoxelGrid,
        start: BlockPos,
        goal: BlockPos,
        budget: usize,
    ) -> Option<Vec<BlockPos>> {
        route(grid, start, goal_at(goal), goal, budget)
    }

    /// A step of one cell along x or z, and at most one up or down.
    fn is_one_step(from: BlockPos, to: BlockPos) -> bool {
        let d = to - from;
        d.x.abs() + d.z.abs() == 1 && d.y.abs() <= 1
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = platform();
        fill(&mut grid, at(7, 4, 7), at(7, 4, 7));
        fill(&mut grid, at(5, 5, 5), at(5, 5, 5));
        fill(&mut grid, at(3, 6, 3), at(3, 6, 3));
        fill(&mut grid, at(4, 7, 4), at(4, 7, 4));

        assert!(standable(&grid, at(2, 4, 2)), "open ground");
        assert!(!standable(&grid, at(2, 5, 2)), "nothing to stand on");
        assert!(!standable(&grid, at(2, 3, 2)), "inside the ground");
        assert!(!standable(&grid, at(7, 4, 7)), "feet in a block");
        assert!(!standable(&grid, at(5, 4, 5)), "block at the knees");
        assert!(!standable(&grid, at(3, 4, 3)), "block at the head");
        assert!(
            standable(&grid, at(4, 4, 4)),
            "a block above the capsule is no obstacle"
        );
        assert!(!standable(&grid, at(40, 4, 40)), "off the ground");
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(3.7, 4.01, -0.2)), at(3, 4, -1));
        assert_eq!(feet_cell(Vec3::new(0.0, 4.0, 0.0)), at(0, 4, 0));
        assert_eq!(feet_cell(Vec3::new(-1.0, -0.5, -3.01)), at(-1, -1, -4));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = platform();

        let route = route_to(&grid, at(2, 4, 5), at(8, 4, 5), ROUTE_NODE_BUDGET)
            .expect("open ground is walkable");

        let expected: Vec<BlockPos> = (2..=8).map(|x| at(x, 4, 5)).collect();
        assert_eq!(walked(at(2, 4, 5), &route), expected);
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = platform();
        fill(&mut grid, at(10, 4, 0), at(19, 4, SIDE - 1));

        let up = route_to(&grid, at(2, 4, 5), at(14, 5, 5), ROUTE_NODE_BUDGET)
            .expect("one block is climbable");
        let down = route_to(&grid, at(14, 5, 5), at(2, 4, 5), ROUTE_NODE_BUDGET)
            .expect("one block is descendable");

        assert_eq!(up.last(), Some(&at(14, 5, 5)));
        assert!(
            up.windows(2).any(|pair| pair[0].y == 4 && pair[1].y == 5),
            "{up:?}"
        );
        assert_eq!(down.last(), Some(&at(2, 4, 5)));
        assert!(
            down.windows(2).any(|pair| pair[0].y == 5 && pair[1].y == 4),
            "{down:?}"
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let across = |wall_height: i32| {
            let mut grid = platform();
            fill(&mut grid, at(10, 4, 0), at(10, 3 + wall_height, SIDE - 1));
            route_to(&grid, at(2, 4, 5), at(15, 4, 5), ROUTE_NODE_BUDGET)
        };

        let low = across(1);
        let high = across(2);

        assert!(low.is_some(), "a one-block wall is a rise to cross");
        assert_eq!(high, None, "two blocks are too high to step");
    }

    #[test]
    fn climbing_needs_headroom() {
        let across = |ceiling: bool| {
            let mut grid = platform();
            fill(&mut grid, at(10, 4, 0), at(19, 4, SIDE - 1));
            if ceiling {
                fill(&mut grid, at(9, 7, 0), at(9, 7, SIDE - 1));
            }
            route_to(&grid, at(2, 4, 5), at(14, 5, 5), ROUTE_NODE_BUDGET)
        };

        let open = across(false);
        let low_ceiling = across(true);

        assert!(open.is_some(), "without the ceiling the rise is climbable");
        assert_eq!(low_ceiling, None, "no room to rise under the ceiling");
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let walled = |height: i32| {
            let mut grid = platform();
            let top = 3 + height;
            fill(&mut grid, at(8, 4, 8), at(12, top, 8));
            fill(&mut grid, at(8, 4, 12), at(12, top, 12));
            fill(&mut grid, at(8, 4, 8), at(8, top, 12));
            fill(&mut grid, at(12, 4, 8), at(12, top, 12));
            route_to(&grid, at(2, 4, 2), at(10, 4, 10), ROUTE_NODE_BUDGET)
        };

        let steppable = walled(1);
        let enclosed = walled(2);

        assert!(steppable.is_some(), "a ring one block high can be crossed");
        assert_eq!(enclosed, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = platform();
        let (start, goal) = (at(2, 4, 5), at(12, 4, 5));

        let starved = route_to(&grid, start, goal, 3);
        let fed = route_to(&grid, start, goal, ROUTE_NODE_BUDGET);

        assert_eq!(starved, None, "ten steps need more than three expansions");
        assert!(fed.is_some());
    }

    #[test]
    fn a_start_that_is_already_a_goal_needs_no_steps() {
        let grid = platform();
        let start = at(4, 4, 4);

        let route = route_to(&grid, start, start, ROUTE_NODE_BUDGET).expect("already there");

        assert_eq!(walked(start, &route), [start]);
    }

    #[test]
    fn a_start_a_block_off_the_ground_is_routed_from_the_neighbouring_cell() {
        let grid = platform();
        let goal = at(8, 4, 5);
        let cases = [
            ("a block above the ground", at(2, 5, 5)),
            ("a block inside the ground", at(2, 3, 5)),
        ];

        for (case, start) in cases {
            let route = route_to(&grid, start, goal, ROUTE_NODE_BUDGET)
                .unwrap_or_else(|| panic!("{case}: a pawn on a slope is routed"));

            assert_eq!(route.last(), Some(&goal), "{case}");
            assert!(
                route.iter().all(|&cell| standable(&grid, cell)),
                "{case}: {route:?}"
            );
        }
    }

    #[test]
    fn the_first_goal_by_route_length_wins() {
        let grid = platform();
        let near = at(5, 4, 5);
        let far = at(14, 4, 5);

        let route = route(
            &grid,
            at(3, 4, 5),
            |cell| cell == near || cell == far,
            far,
            ROUTE_NODE_BUDGET,
        )
        .expect("both goals are reachable");

        assert_eq!(route.last(), Some(&near));
    }

    fn bumpy(heights: &[i32]) -> VoxelGrid {
        let mut grid = platform();
        for (i, &height) in heights.iter().enumerate() {
            let (x, z) = (i as i32 % 10, i as i32 / 10);
            if height > 0 {
                fill(&mut grid, at(x, 4, z), at(x, 3 + height, z));
            }
        }
        grid
    }

    fn column_top(heights: &[i32], x: i32, z: i32) -> BlockPos {
        at(x, 4 + heights[(z * 10 + x) as usize], z)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(0..=2i32, 100),
            gentle in any::<bool>(),
            (sx, sz, gx, gz) in (0..10i32, 0..10i32, 0..10i32, 0..10i32),
        ) {
            let heights: Vec<i32> = if gentle {
                heights.iter().map(|h| (*h).min(1)).collect()
            } else {
                heights
            };
            let grid = bumpy(&heights);
            let start = column_top(&heights, sx, sz);
            let goal = column_top(&heights, gx, gz);

            let found = route_to(&grid, start, goal, ROUTE_NODE_BUDGET);

            prop_assert!(
                !gentle || found.is_some(),
                "one-block steps everywhere always connect {start:?} to {goal:?}"
            );
            if let Some(route) = found {
                let cells = walked(start, &route);
                prop_assert_eq!(cells.last(), Some(&goal));
                for pair in cells.windows(2) {
                    prop_assert!(is_one_step(pair[0], pair[1]), "{:?} to {:?}", pair[0], pair[1]);
                }
                for cell in &cells {
                    prop_assert!(standable(&grid, *cell), "{cell:?} is not standable");
                }
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            (sx, sz, gx, gz) in (0..SIDE, 0..SIDE, 0..SIDE, 0..SIDE),
        ) {
            let (start, goal) = (at(sx, 4, sz), at(gx, 4, gz));

            let first = route_to(&platform(), start, goal, ROUTE_NODE_BUDGET)
                .expect("open ground is walkable");
            let second = route_to(&platform(), start, goal, ROUTE_NODE_BUDGET)
                .expect("open ground is walkable");

            prop_assert_eq!(&first, &second);
            let cells = walked(start, &first);
            let manhattan = ((gx - sx).abs() + (gz - sz).abs()) as usize;
            prop_assert_eq!(cells.len(), manhattan + 1, "a shortest route on open ground");
        }
    }
}

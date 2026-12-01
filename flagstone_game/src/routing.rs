//! Where a pawn can walk: standable cells of the voxel grid and a route between them.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Node expansions one search may spend before it gives up with `None`.
pub const ROUTE_NODE_BUDGET: usize = 4096;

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

const HORIZONTAL: [BlockPos; 4] = [BlockPos::X, BlockPos::NEG_X, BlockPos::Z, BlockPos::NEG_Z];

fn steps(grid: &VoxelGrid, at: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    let headroom_to_climb = !grid.is_solid_at(at + BlockPos::Y * 3);
    HORIZONTAL.into_iter().flat_map(move |side| {
        let level = at + side;
        let up = level + BlockPos::Y;
        let down = level - BlockPos::Y;
        [
            Some(level).filter(|&c| standable(grid, c)),
            Some(up).filter(|&c| headroom_to_climb && standable(grid, c)),
            // The body walks off the edge at its current height, so the source's head cell
            // in the neighbour column must be clear too.
            Some(down)
                .filter(|&c| !grid.is_solid_at(level + BlockPos::Y * 2) && standable(grid, c)),
        ]
        .into_iter()
        .flatten()
    })
}

fn manhattan(a: BlockPos, b: BlockPos) -> i32 {
    (a - b).abs().element_sum()
}

/// The cells to walk through to reach the nearest cell satisfying `is_goal`, in order: `start`
/// itself is left out, the goal cell is last, and the route is empty when `start` is a goal.
///
/// An A* search over standable cells with four horizontal neighbours, a step up or down of one
/// block, a Manhattan heuristic toward `toward`, and ties broken by (f, g, insertion order).
/// A step up needs a fourth cell of air above the current feet. A `start` that is not
/// standable is tried one cell above and one below before the search gives up. `None` when no
/// goal is reachable or `budget` expansions are spent first.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&c| standable(grid, c))?;

    // Nodes in insertion order; the heap orders them by (f, g, insertion index).
    let mut nodes: Vec<(BlockPos, Option<usize>)> = vec![(start, None)];
    let mut open = BinaryHeap::from([Reverse((manhattan(start, toward), 0_i32, 0_usize))]);
    let mut best: HashMap<BlockPos, i32> = HashMap::from([(start, 0)]);
    let mut closed: HashSet<BlockPos> = HashSet::new();
    let mut expanded = 0;

    while let Some(Reverse((_, cost, index))) = open.pop() {
        let (at, _) = nodes[index];
        if !closed.insert(at) {
            continue;
        }
        if is_goal(at) {
            let mut path = Vec::new();
            let mut walk = index;
            while let (cell, Some(parent)) = nodes[walk] {
                path.push(cell);
                walk = parent;
            }
            path.reverse();
            return Some(path);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in steps(grid, at) {
            let next_cost = cost + 1;
            if best.get(&next).is_some_and(|&known| known <= next_cost) {
                continue;
            }
            best.insert(next, next_cost);
            nodes.push((next, Some(index)));
            open.push(Reverse((
                next_cost + manhattan(next, toward),
                next_cost,
                nodes.len() - 1,
            )));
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

    /// A one-block-thick floor at y = 0 over `0..size` in x and z, so standing cells are y = 1.
    fn floor(size: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..size {
            for z in 0..size {
                grid.mutator().place(cell(x, 0, z), 1, None);
            }
        }
        grid
    }

    fn fill(
        grid: &mut VoxelGrid,
        xs: std::ops::Range<i32>,
        ys: std::ops::Range<i32>,
        zs: std::ops::Range<i32>,
    ) {
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    grid.mutator().place(cell(x, y, z), 1, None);
                }
            }
        }
    }

    fn to(x: i32, y: i32, z: i32) -> impl Fn(BlockPos) -> bool {
        let goal = cell(x, y, z);
        move |c| c == goal
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = floor(8);
        let on_floor = cell(3, 1, 3);
        let no_ground = cell(3, 2, 3);
        let inside_ground = cell(3, 0, 3);
        let off_floor = cell(12, 1, 12);
        grid.mutator().place(cell(5, 3, 5), 1, None);
        grid.mutator().place(cell(6, 4, 6), 1, None);
        grid.mutator().place(cell(1, 1, 1), 1, None);

        assert!(standable(&grid, on_floor), "ground below, air above");
        assert!(!standable(&grid, no_ground), "nothing under the feet");
        assert!(!standable(&grid, inside_ground), "the cell itself is solid");
        assert!(!standable(&grid, off_floor), "no ground at all");
        assert!(
            !standable(&grid, cell(5, 1, 5)),
            "a block in the third cell of air is the head's"
        );
        assert!(
            standable(&grid, cell(6, 1, 6)),
            "a block in the fourth cell is above the head"
        );
        assert!(!standable(&grid, cell(1, 1, 1)), "the feet cell is solid");
        assert!(
            standable(&grid, cell(1, 2, 1)),
            "on top of that block there is ground again"
        );
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(2.5, 1.0, 2.5)), cell(2, 1, 2));
        assert_eq!(feet_cell(Vec3::new(2.99, 1.99, 2.01)), cell(2, 1, 2));
        assert_eq!(feet_cell(Vec3::new(-0.5, 3.0, -1.2)), cell(-1, 3, -2));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = floor(12);

        let path = route(
            &grid,
            cell(2, 1, 2),
            to(6, 1, 2),
            cell(6, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            path,
            Some(vec![
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 1, 2),
                cell(6, 1, 2)
            ])
        );
    }

    #[test]
    fn a_route_to_where_the_pawn_stands_is_empty() {
        let grid = floor(12);

        let path = route(
            &grid,
            cell(2, 1, 2),
            to(2, 1, 2),
            cell(2, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(path, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = floor(12);
        fill(&mut grid, 5..6, 1..2, 0..12);

        let path = route(
            &grid,
            cell(2, 1, 2),
            to(8, 1, 2),
            cell(8, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            path,
            Some(vec![
                cell(3, 1, 2),
                cell(4, 1, 2),
                cell(5, 2, 2),
                cell(6, 1, 2),
                cell(7, 1, 2),
                cell(8, 1, 2),
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut wall = floor(12);
        fill(&mut wall, 5..6, 1..3, 0..12);
        let mut enclosed = floor(16);
        for dx in -2..=2_i32 {
            for dz in -2..=2_i32 {
                if dx.abs().max(dz.abs()) == 2 {
                    fill(&mut enclosed, 8 + dx..9 + dx, 1..3, 8 + dz..9 + dz);
                }
            }
        }
        let cases = [
            (
                "a wall across the ground",
                wall,
                cell(2, 1, 2),
                cell(8, 1, 2),
            ),
            (
                "a goal ringed by wall",
                enclosed,
                cell(1, 1, 1),
                cell(8, 1, 8),
            ),
        ];

        for (name, grid, start, goal) in cases {
            let path = route(
                &grid,
                start,
                to(goal.x, goal.y, goal.z),
                goal,
                ROUTE_NODE_BUDGET,
            );

            assert_eq!(path, None, "{name}");
        }
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = floor(12);
        fill(&mut open, 5..6, 1..2, 0..12);
        let mut roofed = floor(12);
        fill(&mut roofed, 5..6, 1..2, 0..12);
        fill(&mut roofed, 4..5, 4..5, 0..12);

        let free = route(
            &open,
            cell(2, 1, 2),
            to(8, 1, 2),
            cell(8, 1, 2),
            ROUTE_NODE_BUDGET,
        );
        let blocked = route(
            &roofed,
            cell(2, 1, 2),
            to(8, 1, 2),
            cell(8, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert!(free.is_some(), "the rise is climbable without the roof");
        assert_eq!(
            blocked, None,
            "no fourth cell of air above the feet to climb into"
        );
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, 0..30, 0..1, 0..3);

        let starved = route(&grid, cell(0, 1, 1), to(25, 1, 1), cell(25, 1, 1), 5);
        let funded = route(
            &grid,
            cell(0, 1, 1),
            to(25, 1, 1),
            cell(25, 1, 1),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(starved, None, "25 steps cannot be found in 5 expansions");
        assert_eq!(funded.map(|p| p.len()), Some(25));
    }

    #[test]
    fn a_start_one_cell_off_the_ground_is_snapped_to_it() {
        let grid = floor(12);

        let from_inside = route(
            &grid,
            cell(2, 0, 2),
            to(4, 1, 2),
            cell(4, 1, 2),
            ROUTE_NODE_BUDGET,
        );
        let from_above = route(
            &grid,
            cell(2, 2, 2),
            to(4, 1, 2),
            cell(4, 1, 2),
            ROUTE_NODE_BUDGET,
        );
        let from_too_high = route(
            &grid,
            cell(2, 3, 2),
            to(4, 1, 2),
            cell(4, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        let expected = Some(vec![cell(3, 1, 2), cell(4, 1, 2)]);
        assert_eq!(
            from_inside, expected,
            "a slope can put the feet cell in the ground"
        );
        assert_eq!(from_above, expected, "or a cell above it");
        assert_eq!(from_too_high, None, "two cells off is not the ground");
    }

    #[test]
    fn the_nearest_of_several_goals_wins() {
        let mut grid = floor(16);
        fill(&mut grid, 6..7, 1..2, 2..3);
        let goals = [cell(5, 1, 2), cell(7, 1, 2)];

        let path = route(
            &grid,
            cell(2, 1, 2),
            |c| goals.contains(&c),
            cell(6, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(path.and_then(|p| p.last().copied()), Some(cell(5, 1, 2)));
    }

    /// Ground heights of an `N` by `N` patch, 0 to 2 blocks above the floor.
    const N: usize = 8;

    fn hills(heights: &[u8]) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in 0..N {
            for z in 0..N {
                for y in 0..=i32::from(heights[x * N + z]) {
                    grid.mutator().place(cell(x as i32, y, z as i32), 1, None);
                }
            }
        }
        grid
    }

    fn stand(heights: &[u8], x: usize, z: usize) -> BlockPos {
        cell(x as i32, i32::from(heights[x * N + z]) + 1, z as i32)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(0u8..3, N * N),
            from in (0..N, 0..N),
            goal in (0..N, 0..N),
        ) {
            let grid = hills(&heights);
            let start = stand(&heights, from.0, from.1);
            let end = stand(&heights, goal.0, goal.1);

            let path = route(&grid, start, |c| c == end, end, ROUTE_NODE_BUDGET);

            if let Some(path) = path {
                let mut previous = start;
                for step in &path {
                    prop_assert!(standable(&grid, *step), "{step} is not standable");
                    let delta = *step - previous;
                    prop_assert_eq!(delta.x.abs() + delta.z.abs(), 1, "{} to {} is not one step", previous, step);
                    prop_assert!(delta.y.abs() <= 1, "{} to {} climbs more than a block", previous, step);
                    previous = *step;
                }
                prop_assert_eq!(previous, end, "the route ends at the goal");
            }
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in proptest::collection::vec(0u8..3, N * N),
            from in (0..N, 0..N),
            goal in (0..N, 0..N),
        ) {
            let start = stand(&heights, from.0, from.1);
            let end = stand(&heights, goal.0, goal.1);

            let first = route(&hills(&heights), start, |c| c == end, end, ROUTE_NODE_BUDGET);
            let second = route(&hills(&heights), start, |c| c == end, end, ROUTE_NODE_BUDGET);

            prop_assert_eq!(first, second);
        }
    }

    /// Side of the walled patch the shortest-route property runs on.
    const SIDE: usize = 9;

    /// Fewest steps between two columns of a flat patch where `walled` columns are two blocks
    /// high, by breadth-first search; `None` when the walls cut them apart.
    fn fewest_steps(walled: &[bool], from: (usize, usize), to: (usize, usize)) -> Option<usize> {
        let mut steps = vec![None; SIDE * SIDE];
        steps[from.0 * SIDE + from.1] = Some(0);
        let mut queue = std::collections::VecDeque::from([from]);
        while let Some((x, z)) = queue.pop_front() {
            let here = steps[x * SIDE + z].expect("queued columns have a distance");
            for (nx, nz) in [
                (x + 1, z),
                (x.wrapping_sub(1), z),
                (x, z + 1),
                (x, z.wrapping_sub(1)),
            ] {
                if nx < SIDE
                    && nz < SIDE
                    && !walled[nx * SIDE + nz]
                    && steps[nx * SIDE + nz].is_none()
                {
                    steps[nx * SIDE + nz] = Some(here + 1);
                    queue.push_back((nx, nz));
                }
            }
        }
        steps[to.0 * SIDE + to.1]
    }

    proptest! {
        #[test]
        fn a_route_around_walls_is_as_short_as_any(
            walled in proptest::collection::vec(proptest::bool::weighted(0.3), SIDE * SIDE),
            from in (0..SIDE, 0..SIDE),
            goal in (0..SIDE, 0..SIDE),
        ) {
            prop_assume!(!walled[from.0 * SIDE + from.1] && !walled[goal.0 * SIDE + goal.1]);
            let mut grid = floor(SIDE as i32);
            for x in 0..SIDE {
                for z in 0..SIDE {
                    if walled[x * SIDE + z] {
                        fill(&mut grid, x as i32..x as i32 + 1, 1..3, z as i32..z as i32 + 1);
                    }
                }
            }
            let end = cell(goal.0 as i32, 1, goal.1 as i32);

            let path = route(
                &grid,
                cell(from.0 as i32, 1, from.1 as i32),
                |c| c == end,
                end,
                ROUTE_NODE_BUDGET,
            );

            prop_assert_eq!(path.map(|p| p.len()), fewest_steps(&walled, from, goal));
        }
    }

    #[test]
    fn open_ground_routes_are_shortest_in_steps() {
        let grid = floor(12);

        let path = route(
            &grid,
            cell(1, 1, 1),
            to(7, 1, 5),
            cell(7, 1, 5),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            path.map(|p| p.len()),
            Some(6 + 4),
            "Manhattan distance, no detours"
        );
    }

    #[test]
    fn the_way_round_a_wall_is_the_shortest_one() {
        let mut grid = floor(16);
        fill(&mut grid, 6..7, 1..3, 0..13);

        let path = route(
            &grid,
            cell(2, 1, 8),
            to(10, 1, 8),
            cell(10, 1, 8),
            ROUTE_NODE_BUDGET,
        )
        .expect("the gap at z = 13 is open");

        assert_eq!(
            path.len(),
            8 + 2 * 5,
            "straight to the gap, through it, and back"
        );
        assert_eq!(path.last(), Some(&cell(10, 1, 8)));
    }

    #[test]
    fn a_dead_end_pocket_does_not_lengthen_the_route() {
        let mut grid = floor(16);
        // A box open to the west in front of the goal, and a wall with a gap at the far end.
        fill(&mut grid, 6..7, 1..3, 0..13);
        fill(&mut grid, 8..9, 1..3, 3..14);
        fill(&mut grid, 7..8, 1..3, 3..4);
        fill(&mut grid, 7..8, 1..3, 13..14);

        let path = route(
            &grid,
            cell(2, 1, 8),
            to(10, 1, 8),
            cell(10, 1, 8),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(path.map(|p| p.len()), Some(8 + 2 * 5 + 2));
    }

    #[test]
    fn descending_needs_headroom() {
        let ledge = |roofed: bool| {
            let mut grid = floor(12);
            fill(&mut grid, 0..5, 1..2, 0..12);
            if roofed {
                fill(&mut grid, 5..6, 4..5, 0..12);
            }
            grid
        };

        let free = route(
            &ledge(false),
            cell(2, 2, 2),
            to(8, 1, 2),
            cell(8, 1, 2),
            ROUTE_NODE_BUDGET,
        );
        let roofed = route(
            &ledge(true),
            cell(2, 2, 2),
            to(8, 1, 2),
            cell(8, 1, 2),
            ROUTE_NODE_BUDGET,
        );

        assert!(free.is_some(), "the drop is walkable without the roof");
        assert_eq!(
            roofed, None,
            "the head would hit the roof stepping off the ledge"
        );
    }

    #[test]
    fn a_block_in_the_cell_above_the_feet_stops_standing() {
        let mut grid = floor(8);
        grid.mutator().place(cell(3, 2, 3), 1, None);

        assert!(!standable(&grid, cell(3, 1, 3)), "the knee-high block");
        assert!(standable(&grid, cell(4, 1, 3)), "its neighbour is clear");
    }

    #[test]
    fn equal_routes_are_broken_by_insertion_order() {
        let grid = floor(16);
        let goals = [cell(4, 1, 6), cell(8, 1, 6)];

        let path = route(
            &grid,
            cell(6, 1, 6),
            |c| goals.contains(&c),
            cell(6, 1, 6),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            path,
            Some(vec![cell(7, 1, 6), cell(8, 1, 6)]),
            "+x is tried before -x"
        );
    }

    #[test]
    fn the_heuristic_steers_a_far_search_within_a_small_budget() {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, 0..40, 0..1, 0..40);

        let path = route(&grid, cell(0, 1, 0), to(30, 1, 0), cell(30, 1, 0), 40);

        assert_eq!(
            path.map(|p| p.len()),
            Some(30),
            "an informed search expands only the line to the goal, not the whole disc around it"
        );
    }

    #[test]
    fn routes_and_cells_work_in_negative_coordinates() {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, -4..4, 0..1, -4..4);
        let start = feet_cell(Vec3::new(-0.5, 1.0, -0.5));

        let path = route(
            &grid,
            start,
            to(-4, 1, -1),
            cell(-4, 1, -1),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(start, cell(-1, 1, -1), "-0.5 is in cell -1, not 0");
        assert!(standable(&grid, start));
        assert!(!standable(&grid, cell(-5, 1, -1)), "off the floor");
        assert_eq!(
            path,
            Some(vec![cell(-2, 1, -1), cell(-3, 1, -1), cell(-4, 1, -1)])
        );
    }
}

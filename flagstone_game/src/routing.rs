//! Walking routes over the voxel ground: which cells a pawn can stand on and the shortest way
//! between them.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;

/// Most cells a search expands before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and three cells of air
/// from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && !grid.is_solid_at(cell)
        && !grid.is_solid_at(cell + BlockPos::Y)
        && !grid.is_solid_at(cell + BlockPos::Y * 2)
}

/// The cell holding the point `feet`.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    let floor = feet.floor();
    BlockPos::new(floor.x as i32, floor.y as i32, floor.z as i32)
}

/// The cheapest walk from `start` to the first cell satisfying `is_goal`, as the cells to step
/// through in order: `start` itself is left out and the goal cell is last, so a start that is a
/// goal gives an empty route. `toward` is the cell the search heads for. `None` when no goal is
/// reachable, or the search expands more than `budget` cells.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    // A pawn on a slope stands a cell off the ground the grid rounds it to.
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&cell| standable(grid, cell))?;
    let heuristic = |cell: BlockPos| {
        let delta = (cell - toward).abs();
        delta.x + delta.y + delta.z
    };

    // Ordered by (f, g, insertion order), so equal routes always resolve the same way.
    let mut open = BinaryHeap::new();
    let mut best: HashMap<[i32; 3], (i32, Option<BlockPos>)> = HashMap::new();
    let mut closed: HashSet<[i32; 3]> = HashSet::new();
    let mut inserted = 0_u64;
    best.insert(start.to_array(), (0, None));
    open.push(Reverse((heuristic(start), 0, inserted, start.to_array())));

    let mut expanded = 0;
    while let Some(Reverse((_, g, _, key))) = open.pop() {
        if !closed.insert(key) {
            continue;
        }
        let cell = BlockPos::from_array(key);
        if is_goal(cell) {
            let mut path = Vec::new();
            let mut at = cell;
            while let Some((_, Some(parent))) = best.get(&at.to_array()) {
                path.push(at);
                at = *parent;
            }
            path.reverse();
            return Some(path);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in steps(grid, cell) {
            let next_key = next.to_array();
            let next_g = g + 1;
            if closed.contains(&next_key)
                || best.get(&next_key).is_some_and(|&(old, _)| old <= next_g)
            {
                continue;
            }
            best.insert(next_key, (next_g, Some(cell)));
            inserted += 1;
            open.push(Reverse((
                next_g + heuristic(next),
                next_g,
                inserted,
                next_key,
            )));
        }
    }
    None
}

/// The cells a pawn standing in `cell` can walk to in one move: a horizontal neighbour, one
/// block up (with a fourth cell of air over the current feet) or one block down.
fn steps(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    const AHEAD: [BlockPos; 4] = [
        BlockPos::new(1, 0, 0),
        BlockPos::new(-1, 0, 0),
        BlockPos::new(0, 0, 1),
        BlockPos::new(0, 0, -1),
    ];
    AHEAD.into_iter().filter_map(move |ahead| {
        let next = cell + ahead;
        if standable(grid, next) {
            Some(next)
        } else if standable(grid, next + BlockPos::Y) && !grid.is_solid_at(cell + BlockPos::Y * 3) {
            Some(next + BlockPos::Y)
        } else if standable(grid, next - BlockPos::Y) && !grid.is_solid_at(next + BlockPos::Y * 2) {
            Some(next - BlockPos::Y)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const GROUND: i32 = 0;
    /// The row a pawn stands in on flat ground.
    const FEET: i32 = 1;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn place(grid: &mut VoxelGrid, x: i32, y: i32, z: i32) {
        grid.mutator().place(cell(x, y, z), 1, None);
    }

    /// Flat ground, one block thick, over `xs` and `zs`.
    fn flat(xs: std::ops::RangeInclusive<i32>, zs: std::ops::RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        for x in xs {
            for z in zs.clone() {
                place(&mut grid, x, GROUND, z);
            }
        }
        grid
    }

    /// A one-block-wide strip of ground along +x.
    fn corridor(length: i32) -> VoxelGrid {
        flat(0..=length, 0..=0)
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn feet_cell_floors_each_axis() {
        assert_eq!(feet_cell(Vec3::new(2.9, 1.0, 0.0)), cell(2, 1, 0));
        assert_eq!(feet_cell(Vec3::new(-0.1, 4.5, -3.5)), cell(-1, 4, -4));
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let ground = || flat(0..=0, 0..=0);
        let at = cell(0, FEET, 0);
        let mut cramped_at_the_feet = ground();
        place(&mut cramped_at_the_feet, 0, FEET, 0);
        let mut cramped_at_the_knees = ground();
        place(&mut cramped_at_the_knees, 0, FEET + 1, 0);
        let mut cramped_at_the_head = ground();
        place(&mut cramped_at_the_head, 0, FEET + 2, 0);
        let mut ceiling_above_the_head = ground();
        place(&mut ceiling_above_the_head, 0, FEET + 3, 0);

        assert!(standable(&ground(), at), "open air over ground");
        assert!(
            !standable(&ground(), cell(0, FEET + 1, 0)),
            "no ground below"
        );
        assert!(!standable(&VoxelGrid::new(16), at), "an empty world");
        assert!(!standable(&cramped_at_the_feet, at), "solid at the feet");
        assert!(!standable(&cramped_at_the_knees, at), "solid one above");
        assert!(!standable(&cramped_at_the_head, at), "solid two above");
        assert!(
            standable(&ceiling_above_the_head, at),
            "three cells of air are enough"
        );
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat(0..=8, 0..=8);

        let route = route_to(&grid, cell(0, FEET, 0), cell(5, FEET, 0));

        let expected: Vec<_> = (1..=5).map(|x| cell(x, FEET, 0)).collect();
        assert_eq!(route, Some(expected));
    }

    #[test]
    fn a_start_that_is_a_goal_needs_no_steps() {
        let grid = flat(0..=2, 0..=2);

        let route = route_to(&grid, cell(1, FEET, 1), cell(1, FEET, 1));

        assert_eq!(route, Some(Vec::new()));
    }

    #[test]
    fn a_route_goes_around_a_tall_obstacle_on_open_ground() {
        let mut grid = flat(0..=6, 0..=4);
        for y in FEET..=FEET + 2 {
            place(&mut grid, 3, y, 2);
        }

        let route = route_to(&grid, cell(0, FEET, 2), cell(6, FEET, 2)).expect("a way round");

        assert_eq!(route.len(), 8, "two extra steps to sidestep: {route:?}");
        assert!(!route.contains(&cell(3, FEET, 2)));
        assert_eq!(route.last(), Some(&cell(6, FEET, 2)));
    }

    /// Ground along +x with a one-block rise over `rise`.
    fn corridor_with_rise(length: i32, rise: std::ops::RangeInclusive<i32>) -> VoxelGrid {
        let mut grid = corridor(length);
        for x in rise {
            place(&mut grid, x, FEET, 0);
        }
        grid
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let grid = corridor_with_rise(8, 3..=5);

        let route = route_to(&grid, cell(0, FEET, 0), cell(8, FEET, 0));

        let expected = vec![
            cell(1, FEET, 0),
            cell(2, FEET, 0),
            cell(3, FEET + 1, 0),
            cell(4, FEET + 1, 0),
            cell(5, FEET + 1, 0),
            cell(6, FEET, 0),
            cell(7, FEET, 0),
            cell(8, FEET, 0),
        ];
        assert_eq!(route, Some(expected));
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = corridor(6);
        place(&mut grid, 3, FEET, 0);
        place(&mut grid, 3, FEET + 1, 0);

        let route = route_to(&grid, cell(0, FEET, 0), cell(6, FEET, 0));

        assert_eq!(route, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let open = corridor_with_rise(6, 3..=3);
        let mut low_ceiling = corridor_with_rise(6, 3..=3);
        place(&mut low_ceiling, 2, FEET + 3, 0);

        let free = route_to(&open, cell(0, FEET, 0), cell(6, FEET, 0));
        let blocked = route_to(&low_ceiling, cell(0, FEET, 0), cell(6, FEET, 0));

        assert!(free.is_some(), "the rise is climbable with headroom");
        assert!(
            standable(&low_ceiling, cell(2, FEET, 0)),
            "setup: the cell under the low ceiling is standable"
        );
        assert_eq!(blocked, None, "a fourth air cell is needed to step up");
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut grid = flat(0..=10, 0..=10);
        for x in 4..=6 {
            for z in 4..=6 {
                if (x, z) != (5, 5) {
                    place(&mut grid, x, FEET, z);
                    place(&mut grid, x, FEET + 1, z);
                }
            }
        }

        let route = route_to(&grid, cell(0, FEET, 0), cell(5, FEET, 5));

        assert_eq!(route, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = corridor(30);
        let start = cell(0, FEET, 0);
        let goal = cell(20, FEET, 0);

        let starved = route(&grid, start, |c| c == goal, goal, 10);
        let fed = route(&grid, start, |c| c == goal, goal, 100);
        let default = route_to(&grid, start, goal);

        assert_eq!(starved, None, "twenty steps do not fit in ten expansions");
        assert_eq!(fed.map(|r| r.len()), Some(20));
        assert_eq!(default.map(|r| r.len()), Some(20));
        assert_eq!(ROUTE_NODE_BUDGET, 4096);
    }

    #[test]
    fn a_start_one_cell_off_the_ground_still_routes() {
        let grid = flat(0..=6, 0..=0);
        let goal = cell(5, FEET, 0);

        let floating = route_to(&grid, cell(0, FEET + 1, 0), goal);
        let sunk = route_to(&grid, cell(0, GROUND, 0), goal);

        for (name, route) in [("one above", floating), ("one below", sunk)] {
            let route = route.unwrap_or_else(|| panic!("{name}: no route"));
            assert_eq!(route.last(), Some(&goal), "{name}");
            assert_eq!(route.len(), 5, "{name}: {route:?}");
        }
    }

    #[test]
    fn a_start_far_from_any_ground_has_no_route() {
        let grid = flat(0..=6, 0..=0);

        let route = route_to(&grid, cell(0, FEET + 4, 0), cell(5, FEET, 0));

        assert_eq!(route, None);
    }

    /// Ground columns `heights[x][z]` blocks high (1 or 2).
    fn terrain(heights: &[Vec<i32>], reversed: bool) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        let mut columns: Vec<(i32, i32, i32)> = Vec::new();
        for (x, row) in heights.iter().enumerate() {
            for (z, &height) in row.iter().enumerate() {
                columns.push((x as i32, z as i32, height));
            }
        }
        if reversed {
            columns.reverse();
        }
        for (x, z, height) in columns {
            for y in 0..height {
                place(&mut grid, x, y, z);
            }
        }
        grid
    }

    fn height_maps() -> impl Strategy<Value = Vec<Vec<i32>>> {
        proptest::collection::vec(proptest::collection::vec(1..=2i32, 6), 6)
    }

    fn standing(heights: &[Vec<i32>], x: usize, z: usize) -> BlockPos {
        cell(x as i32, heights[x][z], z as i32)
    }

    proptest! {
        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in height_maps(),
            from in (0..6usize, 0..6usize),
            to in (0..6usize, 0..6usize),
        ) {
            let grid = terrain(&heights, false);
            let start = standing(&heights, from.0, from.1);
            let goal = standing(&heights, to.0, to.1);

            let route = route_to(&grid, start, goal).expect("connected terrain");

            let mut previous = start;
            for step in &route {
                prop_assert!(standable(&grid, *step), "{step:?} is not standable");
                let delta = *step - previous;
                prop_assert_eq!(delta.x.abs() + delta.z.abs(), 1, "{:?} to {:?}", previous, step);
                prop_assert!(delta.y.abs() <= 1, "{:?} to {:?}", previous, step);
                previous = *step;
            }
            prop_assert_eq!(previous, goal);
        }

        #[test]
        fn the_same_grid_gives_the_same_route(
            heights in height_maps(),
            from in (0..6usize, 0..6usize),
            to in (0..6usize, 0..6usize),
        ) {
            let start = standing(&heights, from.0, from.1);
            let goal = standing(&heights, to.0, to.1);
            let grid = terrain(&heights, false);
            let rebuilt = terrain(&heights, true);

            let first = route_to(&grid, start, goal);
            let again = route_to(&grid, start, goal);
            let from_rebuilt = route_to(&rebuilt, start, goal);

            prop_assert_eq!(&first, &again);
            prop_assert_eq!(&first, &from_rebuilt);
        }

        #[test]
        fn a_route_over_height_one_ground_always_exists_and_is_manhattan_short(
            from in (0..6usize, 0..6usize),
            to in (0..6usize, 0..6usize),
        ) {
            let heights = vec![vec![1; 6]; 6];
            let grid = terrain(&heights, false);
            let start = standing(&heights, from.0, from.1);
            let goal = standing(&heights, to.0, to.1);

            let route = route_to(&grid, start, goal).expect("open flat ground");

            let manhattan = (goal.x - start.x).abs() + (goal.z - start.z).abs();
            prop_assert_eq!(route.len() as i32, manhattan);
        }
    }
}

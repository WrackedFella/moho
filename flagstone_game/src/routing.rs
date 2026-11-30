//! Where a pawn can stand and how it gets from one such place to another over the voxel
//! ground.

use flagstone_voxel::{BlockPos, VoxelGrid};
use glam::Vec3;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

/// Most cells a search expands before it gives up.
pub const ROUTE_NODE_BUDGET: usize = 4096;

/// Whether a pawn can stand with its feet in `cell`: solid ground below and air for the
/// capsule's height from the feet up.
pub fn standable(grid: &VoxelGrid, cell: BlockPos) -> bool {
    grid.is_solid_at(cell - BlockPos::Y)
        && (0..CAPSULE_CELLS).all(|up| !grid.is_solid_at(cell + BlockPos::Y * up))
}

/// Cells of air from the feet up the 2.3 m capsule needs.
const CAPSULE_CELLS: i32 = 3;

/// The cell holding a pawn's feet.
pub fn feet_cell(feet: Vec3) -> BlockPos {
    feet.floor().as_ivec3()
}

fn manhattan(a: BlockPos, b: BlockPos) -> u32 {
    a.x.abs_diff(b.x) + a.y.abs_diff(b.y) + a.z.abs_diff(b.z)
}

/// Where a pawn standing in `cell` can step next: four horizontal neighbours, one block up
/// (with a fourth cell of air over the feet) or one block down.
fn steps(grid: &VoxelGrid, cell: BlockPos) -> impl Iterator<Item = BlockPos> + '_ {
    const SIDES: [BlockPos; 4] = [
        BlockPos::new(1, 0, 0),
        BlockPos::new(-1, 0, 0),
        BlockPos::new(0, 0, 1),
        BlockPos::new(0, 0, -1),
    ];
    let headroom = !grid.is_solid_at(cell + BlockPos::Y * CAPSULE_CELLS);
    SIDES.into_iter().filter_map(move |side| {
        let level = cell + side;
        [
            Some(level),
            headroom.then_some(level + BlockPos::Y),
            Some(level - BlockPos::Y),
        ]
        .into_iter()
        .flatten()
        .find(|&candidate| standable(grid, candidate))
    })
}

/// The cells to walk, in order and without `start`, from `start` to the first cell `is_goal`
/// accepts; empty when `start` is one. Steps are the four horizontal neighbours, one block up
/// or down. `toward` steers the search; `None` when no goal is reachable within `budget`
/// expansions.
pub fn route(
    grid: &VoxelGrid,
    start: BlockPos,
    is_goal: impl Fn(BlockPos) -> bool,
    toward: BlockPos,
    budget: usize,
) -> Option<Vec<BlockPos>> {
    let start = [start, start + BlockPos::Y, start - BlockPos::Y]
        .into_iter()
        .find(|&candidate| standable(grid, candidate))?;

    // Ordered by (f, g, insertion order): the same grid always gives the same route.
    let mut open = BinaryHeap::new();
    let mut best_g: HashMap<BlockPos, u32> = HashMap::from([(start, 0)]);
    let mut parent: HashMap<BlockPos, BlockPos> = HashMap::new();
    let mut closed: HashSet<BlockPos> = HashSet::new();
    let mut inserted = 0_u64;
    open.push(Reverse((
        manhattan(start, toward),
        0_u32,
        inserted,
        start.to_array(),
    )));
    let mut expanded = 0;

    while let Some(Reverse((_, g, _, cell))) = open.pop() {
        let cell = BlockPos::from_array(cell);
        if !closed.insert(cell) {
            continue;
        }
        if is_goal(cell) {
            let mut path = Vec::new();
            let mut at = cell;
            while at != start {
                path.push(at);
                at = parent[&at];
            }
            path.reverse();
            return Some(path);
        }
        if expanded >= budget {
            return None;
        }
        expanded += 1;
        for next in steps(grid, cell) {
            let next_g = g + 1;
            if closed.contains(&next) || best_g.get(&next).is_some_and(|&known| known <= next_g) {
                continue;
            }
            best_g.insert(next, next_g);
            parent.insert(next, cell);
            inserted += 1;
            open.push(Reverse((
                next_g + manhattan(next, toward),
                next_g,
                inserted,
                next.to_array(),
            )));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::ops::RangeInclusive;

    fn cell(x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos::new(x, y, z)
    }

    fn fill(
        grid: &mut VoxelGrid,
        xs: RangeInclusive<i32>,
        ys: RangeInclusive<i32>,
        zs: RangeInclusive<i32>,
    ) {
        for x in xs {
            for y in ys.clone() {
                for z in zs.clone() {
                    grid.mutator().place(cell(x, y, z), 1, None);
                }
            }
        }
    }

    /// A one-block-thick floor of blocks at `y = 0`, `size` blocks on a side; standing cells
    /// have their feet at `y = 1`.
    fn flat(size: i32) -> VoxelGrid {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, 0..=size - 1, 0..=0, 0..=size - 1);
        grid
    }

    fn route_to(grid: &VoxelGrid, start: BlockPos, goal: BlockPos) -> Option<Vec<BlockPos>> {
        route(grid, start, |c| c == goal, goal, ROUTE_NODE_BUDGET)
    }

    #[test]
    fn standable_needs_ground_below_and_the_capsules_height_of_air() {
        let mut grid = flat(8);
        grid.mutator().place(cell(2, 3, 2), 1, None);
        grid.mutator().place(cell(3, 4, 3), 1, None);
        grid.mutator().place(cell(4, 2, 4), 1, None);
        grid.mutator().place(cell(5, 1, 5), 1, None);

        assert!(standable(&grid, cell(1, 1, 1)), "open ground");
        assert!(!standable(&grid, cell(1, 2, 1)), "air below the feet");
        assert!(!standable(&grid, cell(1, 0, 1)), "inside the ground");
        assert!(
            !standable(&grid, cell(2, 1, 2)),
            "a block in the third air cell leaves the capsule too little room"
        );
        assert!(
            standable(&grid, cell(3, 1, 3)),
            "a block just above the capsule's three cells is clear of it"
        );
        assert!(
            !standable(&grid, cell(4, 1, 4)),
            "a block in the second air cell"
        );
        assert!(!standable(&grid, cell(5, 1, 5)), "the cell itself is solid");
        assert!(standable(&grid, cell(5, 2, 5)), "a block is ground too");
    }

    #[test]
    fn feet_cell_floors_the_position() {
        assert_eq!(feet_cell(Vec3::new(1.7, 4.0, -0.2)), cell(1, 4, -1));
        assert_eq!(feet_cell(Vec3::new(0.0, 0.99, 3.5)), cell(0, 0, 3));
        assert_eq!(feet_cell(Vec3::new(-0.5, -0.01, -1.0)), cell(-1, -1, -1));
    }

    #[test]
    fn a_route_on_flat_ground_is_a_straight_line() {
        let grid = flat(10);

        let found = route_to(&grid, cell(0, 1, 0), cell(5, 1, 0));

        assert_eq!(
            found,
            Some(vec![
                cell(1, 1, 0),
                cell(2, 1, 0),
                cell(3, 1, 0),
                cell(4, 1, 0),
                cell(5, 1, 0)
            ])
        );
    }

    #[test]
    fn a_start_that_is_the_goal_needs_no_steps() {
        let grid = flat(10);

        let found = route_to(&grid, cell(3, 1, 3), cell(3, 1, 3));

        assert_eq!(found, Some(Vec::new()));
    }

    #[test]
    fn a_route_climbs_a_one_block_rise_and_descends_it() {
        let mut grid = flat(10);
        fill(&mut grid, 3..=3, 1..=1, 0..=9);

        let found = route_to(&grid, cell(0, 1, 0), cell(6, 1, 0));

        assert_eq!(
            found,
            Some(vec![
                cell(1, 1, 0),
                cell(2, 1, 0),
                cell(3, 2, 0),
                cell(4, 1, 0),
                cell(5, 1, 0),
                cell(6, 1, 0)
            ])
        );
    }

    #[test]
    fn a_two_block_wall_blocks_the_route() {
        let mut grid = flat(10);
        fill(&mut grid, 3..=3, 1..=2, 0..=9);

        let found = route_to(&grid, cell(0, 1, 0), cell(6, 1, 0));

        assert_eq!(found, None);
    }

    #[test]
    fn climbing_needs_headroom() {
        let mut open = flat(10);
        fill(&mut open, 3..=3, 1..=1, 0..=9);
        let mut roofed = flat(10);
        fill(&mut roofed, 3..=3, 1..=1, 0..=9);
        fill(&mut roofed, 2..=2, 4..=4, 0..=9);

        let without_roof = route_to(&open, cell(0, 1, 0), cell(6, 1, 0));
        let with_roof = route_to(&roofed, cell(0, 1, 0), cell(6, 1, 0));

        assert!(without_roof.is_some(), "the rise climbs with room above");
        assert_eq!(
            with_roof, None,
            "a block over the cell below the rise stops the climb"
        );
    }

    #[test]
    fn an_enclosed_goal_has_no_route() {
        let mut open = flat(12);
        let mut enclosed = flat(12);
        for grid in [&mut open, &mut enclosed] {
            fill(grid, 5..=5, 1..=2, 6..=6);
            fill(grid, 7..=7, 1..=2, 6..=6);
            fill(grid, 6..=6, 1..=2, 5..=5);
        }
        fill(&mut enclosed, 6..=6, 1..=2, 7..=7);

        let through_the_gap = route_to(&open, cell(0, 1, 0), cell(6, 1, 6));
        let sealed = route_to(&enclosed, cell(0, 1, 0), cell(6, 1, 6));

        assert!(through_the_gap.is_some(), "the open side is a way in");
        assert_eq!(sealed, None);
    }

    #[test]
    fn the_node_budget_ends_a_search_with_none() {
        let grid = flat(30);

        let starved = route(
            &grid,
            cell(0, 1, 0),
            |c| c == cell(20, 1, 0),
            cell(20, 1, 0),
            5,
        );
        let fed = route_to(&grid, cell(0, 1, 0), cell(20, 1, 0));

        assert_eq!(starved, None);
        assert_eq!(fed.map(|steps| steps.len()), Some(20));
    }

    #[test]
    fn a_start_a_cell_off_the_ground_is_tried_one_below_and_one_above() {
        let grid = flat(10);
        let expected = Some(vec![cell(1, 1, 0), cell(2, 1, 0), cell(3, 1, 0)]);

        let from_above = route_to(&grid, cell(0, 2, 0), cell(3, 1, 0));
        let from_inside = route_to(&grid, cell(0, 0, 0), cell(3, 1, 0));

        assert_eq!(from_above, expected);
        assert_eq!(from_inside, expected);
    }

    #[test]
    fn a_start_buried_in_solid_ground_has_no_route() {
        let mut grid = VoxelGrid::new(16);
        fill(&mut grid, 0..=11, 0..=4, 0..=11);

        let found = route_to(&grid, cell(5, 2, 5), cell(8, 5, 5));

        assert_eq!(found, None);
    }

    #[test]
    fn manhattan_sums_the_distance_along_each_axis() {
        assert_eq!(manhattan(cell(0, 0, 0), cell(1, 2, 3)), 6);
        assert_eq!(manhattan(cell(3, -2, 5), cell(-1, 4, 5)), 10);
        assert_eq!(manhattan(cell(2, 2, 2), cell(2, 2, 2)), 0);
    }

    #[test]
    fn a_guided_search_fits_a_budget_a_blind_one_would_overrun() {
        let grid = flat(20);

        let found = route(
            &grid,
            cell(0, 1, 0),
            |c| c == cell(10, 1, 0),
            cell(10, 1, 0),
            15,
        );

        assert_eq!(found.map(|steps| steps.len()), Some(10));
    }

    #[test]
    fn equal_routes_are_taken_in_a_fixed_order() {
        let grid = flat(10);

        let diagonal = route_to(&grid, cell(0, 1, 0), cell(2, 1, 2));
        let either_side = route(
            &grid,
            cell(5, 1, 5),
            |c| c.x == 3 || c.x == 7,
            cell(5, 1, 5),
            ROUTE_NODE_BUDGET,
        );

        assert_eq!(
            diagonal,
            Some(vec![
                cell(1, 1, 0),
                cell(2, 1, 0),
                cell(2, 1, 1),
                cell(2, 1, 2)
            ])
        );
        assert_eq!(
            either_side,
            Some(vec![cell(6, 1, 5), cell(7, 1, 5)]),
            "east is tried before west"
        );
    }

    #[test]
    fn the_same_grid_gives_the_same_route() {
        let first = route_to(&flat(10), cell(0, 1, 0), cell(7, 1, 7));
        let second = route_to(&flat(10), cell(0, 1, 0), cell(7, 1, 7));

        assert_eq!(first, second);
        assert_eq!(
            first.map(|steps| steps.len()),
            Some(14),
            "a shortest route over open ground"
        );
    }

    const SIDE: usize = 6;

    /// Ground of `heights` blocks per column over a `SIDE` by `SIDE` patch, and the cell a
    /// pawn stands in on column `(x, z)`.
    fn terrain(heights: &[i32]) -> (VoxelGrid, impl Fn(usize, usize) -> BlockPos + '_) {
        let mut grid = VoxelGrid::new(16);
        for x in 0..SIDE {
            for z in 0..SIDE {
                let height = heights[x * SIDE + z];
                fill(
                    &mut grid,
                    x as i32..=x as i32,
                    0..=height - 1,
                    z as i32..=z as i32,
                );
            }
        }
        (grid, move |x, z| {
            cell(x as i32, heights[x * SIDE + z], z as i32)
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]

        #[test]
        fn every_route_cell_is_standable_and_adjacent_to_the_previous(
            heights in proptest::collection::vec(1..=3_i32, SIDE * SIDE),
            gentle in proptest::collection::vec(1..=2_i32, SIDE * SIDE),
            (sx, sz, gx, gz) in (0..SIDE, 0..SIDE, 0..SIDE, 0..SIDE),
        ) {
            for (heights, every_pair_reachable) in [(&heights, false), (&gentle, true)] {
                let (grid, standing) = terrain(heights);
                let (start, goal) = (standing(sx, sz), standing(gx, gz));

                let found = route_to(&grid, start, goal);

                if every_pair_reachable {
                    prop_assert!(found.is_some(), "no route from {:?} to {:?}", start, goal);
                }
                if let Some(steps) = found {
                    prop_assert_eq!(steps.last().copied().unwrap_or(start), goal);
                    let mut previous = start;
                    for step in steps {
                        prop_assert!(standable(&grid, step), "{:?} is not standable", step);
                        let across = (step.x - previous.x).abs() + (step.z - previous.z).abs();
                        prop_assert_eq!(across, 1, "{:?} after {:?}", step, previous);
                        prop_assert!((step.y - previous.y).abs() <= 1, "{:?} after {:?}", step, previous);
                        previous = step;
                    }
                }
            }
        }
    }
}

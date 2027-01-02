use std::sync::Arc;

use glam::Vec3;
use moho_level::NavMesh;
use moho_render_api::WorldMesh;
use searchlight_rules::prelude::*;

use super::world::box_mesh;
use crate::arena::{Arena, ArenaControl, nav_profile};
use crate::brain::EnemyTuning;
use crate::control::ControlAction;
use crate::ladder::Ladder;
use crate::mode::ArenaMode;
use crate::sim::{SearchlightSim, SimConfig, Start};
use crate::wave::WaveTuning;

/// `arena` with the action of control `i` set to `actions[i]`.
///
/// # Panics
/// If `actions` is not one per control.
pub(crate) fn with_actions(arena: Arc<Arena>, actions: &[ControlAction]) -> Arc<Arena> {
    let mut arena = Arc::unwrap_or_clone(arena);
    assert_eq!(
        arena.controls.len(),
        actions.len(),
        "one action per control"
    );
    for (control, action) in arena.controls.iter_mut().zip(actions) {
        control.action = action.clone();
    }
    Arc::new(arena)
}

/// A control action giving `count` of `item`.
pub(crate) fn giving(item: &str, count: u32) -> ControlAction {
    ControlAction::Give {
        item: ItemId::new(item),
        count: std::num::NonZeroU32::new(count).expect("a test count is positive"),
    }
}

/// An arena of a 60 m square floor (top at y = 0) plus one `World` box per `(min, max)` pair,
/// with the given spawns and patrol route and no dummies.
pub(crate) fn arena_with(
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
) -> Arc<Arena> {
    arena_on(60.0, boxes, player, enemies, route)
}

/// [`arena_with`] on a square floor `floor_size` metres across, centred on the origin.
pub(crate) fn arena_on(
    floor_size: f32,
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
) -> Arc<Arena> {
    build_arena(floor_size, boxes, player, enemies, route, &[])
}

/// Like [`arena_with`], plus one next-wave control per `(min, max)` box in `controls`, in
/// order, so control `i` is the `i`th box.
pub(crate) fn arena_with_controls(
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
    controls: &[(Vec3, Vec3)],
) -> Arc<Arena> {
    build_arena(60.0, boxes, player, enemies, route, controls)
}

fn build_arena(
    floor_size: f32,
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
    controls: &[(Vec3, Vec3)],
) -> Arc<Arena> {
    let half = floor_size / 2.0;
    let floor = (Vec3::new(-half, -1.0, -half), Vec3::new(half, 0.0, half));
    let meshes: Vec<WorldMesh> = std::iter::once(&floor)
        .chain(boxes)
        .map(|&(min, max)| box_mesh(min, max))
        .collect();
    let controls: Vec<ArenaControl> = controls
        .iter()
        .map(|&(min, max)| ArenaControl {
            action: ControlAction::NextWave,
            mesh: box_mesh(min, max),
        })
        .collect();
    let solids: Vec<WorldMesh> = meshes
        .iter()
        .cloned()
        .chain(controls.iter().map(|control| control.mesh.clone()))
        .collect();
    let nav = Arc::new(NavMesh::build(&solids, nav_profile()).expect("box worlds build a navmesh"));
    Arc::new(Arena {
        controls,
        material_names: vec![None; meshes.len()],
        meshes,
        nav,
        nav_fallback: false,
        baked_solids: Vec::new(),
        player_spawn: player,
        dummy_spawns: Vec::new(),
        enemy_spawns: enemies.to_vec(),
        route: route.to_vec(),
        covers: Vec::new(),
        menu_cameras: Vec::new(),
        mirrors: Vec::new(),
        water: Vec::new(),
        ladders: Vec::new(),
    })
}

/// `arena` with `ladders` as its ladders, in order, so ladder `i` is `ladders[i]`.
pub(crate) fn with_ladders(arena: Arc<Arena>, ladders: &[Ladder]) -> Arc<Arena> {
    Arc::new(Arena {
        ladders: ladders.to_vec(),
        ..Arc::unwrap_or_clone(arena)
    })
}

/// A sim over `arena` that starts with no enemy and then stands one group for each
/// `(marker, grades)` pair, in order, as the waves do.
///
/// # Panics
/// If a group has no room at its marker.
pub(crate) fn sim_with_groups(
    arena: Arc<Arena>,
    config: SimConfig,
    groups: &[(usize, &[Grade])],
) -> SearchlightSim {
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    for &(marker, grades) in groups {
        sim.spawn_group(marker, grades)
            .unwrap_or_else(|error| panic!("the group at marker {marker} has room: {error}"));
    }
    sim
}

/// Enemy tuning with a 3-tick reaction (so the first shot is on tick 2), a 4-tick cooldown,
/// 10 damage, no aim error and a fast turn.
pub(crate) fn enemy_tuning() -> EnemyTuning {
    EnemyTuning {
        sight_range: 30.0,
        view_half_angle: 60.0_f32.to_radians(),
        reaction_ticks: 3,
        cooldown_ticks: 4,
        damage: 10,
        aim_error: 0.0,
        turn_rate: 6.0,
        patrol_speed: 0.5,
        arrive_radius: 0.5,
        fire_cone: 0.1,
        cover_range: 15.0,
        cover_ticks: 240,
        cover_stall_ticks: 60,
        chase_ticks: 600,
        cover_hide_height: 0.9,
        near_miss_radius: 1.5,
        lift_range: 10.0,
        hearing_range: 20.0,
        wake_min_ticks: 6,
        wake_max_ticks: 30,
        seed: 7,
    }
}

/// Waves of experienced enemies that open with `first_size` enemies, grow by one and score 100
/// a kill.
pub(crate) fn wave_tuning(first_size: u32) -> WaveTuning {
    WaveTuning::new(first_size, 1, 100)
        .expect("a positive first wave and growth are valid")
        .with_mix(GradeMix::only(Grade::Experienced))
}

/// The wave and score of a mode that runs waves.
pub(crate) trait WaveScore {
    fn wave(&self) -> u32;
    fn score(&self) -> u32;
}

impl WaveScore for ArenaMode {
    fn wave(&self) -> u32 {
        self.tally().expect("this mode runs waves").wave
    }

    fn score(&self) -> u32 {
        self.tally().expect("this mode runs waves").score
    }
}

//! A strategy-view world for the tests of what a pawn does on its own: flat ground with the
//! pawn standing on it, marks to give it, and a way to run ticks until something happens.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::{IVec3, UVec2, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

pub(crate) const DT: f32 = 1.0 / 60.0;

/// Height of the ground's top face; the blocks below it are solid.
pub(crate) const SURFACE: i32 = 28;

/// Half the capsule's height: how far its centre stands above the ground.
pub(crate) const CENTRE_HEIGHT: f32 = 1.15;

/// Where the pawn starts: its feet on the ground, centred in a block.
pub(crate) const PAWN_FEET: Vec3 = Vec3::new(6.5, SURFACE as f32, 8.5);

/// A playing strategy view over smooth ground, x `0..32`, y `0..28`, z `0..16`, with the pawn
/// settled on it at [`PAWN_FEET`] and nothing marked.
pub(crate) fn strategy_world() -> App {
    let mut app = crate::app::cut_caps::tests::ground_app();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    app.viewport = UVec2::new(1280, 720);
    app.input.focused = true;
    let centre = PAWN_FEET + Vec3::Y * (CENTRE_HEIGHT + 0.05);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
    app.physics.spawn_player(centre);
    settle(&mut app);
    app
}

/// Lets the pawn's body fall onto the ground and rest, and puts the simulation where it stands.
fn settle(app: &mut App) {
    let settings = moho_physics::MoveSettings {
        max_speed: 4.0,
        ground_accel: 360.0,
        friction: 60.0,
        stop_speed: 1.0,
        air_accel: 360.0,
        air_speed_cap: 4.0,
        gravity: None,
        jump_speed: 8.0,
        max_velocity: 90.0,
        autohop: true,
        crouch_ticks: 0,
        prone_ticks: 0,
        lean_ticks: 0,
    };
    let idle = moho_physics::CharacterCommand::default();
    for _ in 0..120 {
        app.physics.move_character(&idle, &settings, DT);
        app.physics.step(DT);
    }
    let state = pawn_state(app);
    assert!(
        state.grounded && (state.position.y - SURFACE as f32 - CENTRE_HEIGHT).abs() < 0.2,
        "the pawn rests on the ground: {state:?}"
    );
    app.simulation
        .set_position_yaw_pitch(state.position, state.yaw, state.pitch);
}

/// The block at `pos` as an ore block of `resource`, or a plain one for `None`; marked.
pub(crate) fn mark_block(app: &mut App, pos: BlockPos, resource: Option<u32>) {
    app.light_system
        .as_mut()
        .expect("light system")
        .grid_mut()
        .mutator()
        .place(pos, 0, resource);
    app.colony.marks.toggle(pos.to_array());
}

/// A wall one block high across the whole depth of the ground at `x`, meshed.
pub(crate) fn raise_wall(app: &mut App, x: i32) {
    let grid = app.light_system.as_mut().expect("light system").grid_mut();
    for z in 0..16 {
        grid.mutator().place(BlockPos::new(x, SURFACE, z), 0, None);
    }
    let chunk = VoxelChunk::from_grid_lod(grid, IVec3::new(x >> 4, SURFACE >> 4, 0), 0);
    insert_chunk(app, chunk);
}

pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

pub(crate) fn is_solid(app: &App, pos: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(pos)
}

/// Runs `ticks` game ticks.
pub(crate) fn run(app: &mut App, ticks: u32) {
    HeadlessLoop::<App>::new(LoopConfig::new(flagstone_game::TICK_HZ)).step(app, ticks);
}

/// Runs one tick at a time, at most `limit`, calling `after` once each; stops after the first
/// tick for which it returns true, and returns the number of ticks run, `None` if it never did.
pub(crate) fn run_until(
    app: &mut App,
    limit: u32,
    mut after: impl FnMut(&App) -> bool,
) -> Option<u32> {
    let mut sim = HeadlessLoop::<App>::new(LoopConfig::new(flagstone_game::TICK_HZ));
    for tick in 1..=limit {
        sim.step(app, 1);
        if after(app) {
            return Some(tick);
        }
    }
    None
}

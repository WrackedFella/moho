//! Test support: a strategy-view world with a pawn standing on meshed, collidable ground.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk, VoxelGrid};
use glam::Vec3;

pub(crate) const DT: f32 = 1.0 / 60.0;

/// Cells along x and z of the floor, which is one block thick at y = 0.
pub(crate) const FLOOR: i32 = 24;

/// The pawn's capsule centre above its feet, as drawn.
const EYE_HEIGHT: f32 = 1.15;

/// Where the pawn starts: the centre of cell `(2, 1, 2)`.
pub(crate) const START_CELL: [i32; 3] = [2, 1, 2];

const SETTLE: moho_physics::MoveSettings = moho_physics::MoveSettings {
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

/// A playing app in the strategy view over a flat floor plus whatever `build` adds to the grid,
/// meshed into the renderer and physics, with the pawn settled on the floor at [`START_CELL`].
pub(crate) fn world(build: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app.light_system.as_mut().expect("light system").grid_mut();
    for x in 0..FLOOR {
        for z in 0..FLOOR {
            grid.mutator().place(BlockPos::new(x, 0, z), 1, None);
        }
    }
    build(grid);
    let chunks: Vec<VoxelChunk> = grid
        .chunk_positions()
        .collect::<Vec<_>>()
        .into_iter()
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    let [x, y, z] = START_CELL;
    let centre = Vec3::new(x as f32 + 0.5, y as f32 + EYE_HEIGHT + 0.02, z as f32 + 0.5);
    app.physics.spawn_player(centre);
    for _ in 0..60 {
        app.physics
            .move_character(&moho_physics::CharacterCommand::default(), &SETTLE, DT);
        app.physics.step(DT);
    }
    let settled = pawn_state(&app);
    assert!(
        settled.grounded,
        "the pawn did not settle on the meshed floor: {settled:?}"
    );
    app.simulation
        .set_position_yaw_pitch(settled.position, settled.yaw, settled.pitch);
    app
}

pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the pawn was spawned"))
        .expect("the pawn exists")
}

pub(crate) fn is_solid(app: &App, at: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(BlockPos::from_array(at))
}

/// Runs one tick of the game loop.
pub(crate) fn tick(app: &mut App) {
    moho_app::HeadlessLoop::<App>::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ))
        .step(app, 1);
}

/// Runs ticks, one at a time, until `done` holds after one or `limit` ticks have run; the
/// number of ticks run, or `None` when `limit` was reached first.
pub(crate) fn run_until(
    app: &mut App,
    limit: u32,
    mut done: impl FnMut(&App) -> bool,
) -> Option<u32> {
    let mut game =
        moho_app::HeadlessLoop::<App>::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ));
    for ran in 1..=limit {
        game.step(app, 1);
        if done(app) {
            return Some(ran);
        }
    }
    None
}

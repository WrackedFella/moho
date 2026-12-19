//! Test fixture: a strategy-view world with real ground, chunk meshes and physics, and the
//! idle pawn standing on it.

use crate::App;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};
use moho_app::{HeadlessLoop, LoopConfig};

/// The ground is solid below this height; a standing pawn's feet are at it.
pub(crate) const GROUND_TOP: i32 = 8;

/// Ground and mesh extent in blocks along x and z.
const GROUND_SIZE: i32 = 32;

/// Ticks the pawn is given to settle onto the ground before a test starts.
const SETTLE_TICKS: u32 = 60;

pub(crate) fn tick_loop() -> HeadlessLoop<App> {
    HeadlessLoop::new(LoopConfig::new(flagstone_game::TICK_HZ))
}

/// A playing app in the strategy view over smooth ground at `y < GROUND_TOP` across
/// `0..32` in x and z, meshed as four chunks with `extra` blocks added first, and the pawn
/// standing at `stand` (x, z) on its surface, settled and idle.
pub(crate) fn colony_app(extra: impl FnOnce(&mut VoxelGrid), stand: (f32, f32)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator().fill_region(
        IVec3::ZERO,
        IVec3::new(GROUND_SIZE - 1, GROUND_TOP - 1, GROUND_SIZE - 1),
        1,
    );
    extra(grid);
    let chunks: Vec<VoxelChunk> = (0..GROUND_SIZE / 16)
        .flat_map(|x| (0..GROUND_SIZE / 16).map(move |z| IVec3::new(x, 0, z)))
        .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
        .collect();
    for chunk in chunks {
        crate::app::world_geometry::insert_chunk(&mut app, chunk);
    }

    let spawn = Vec3::new(stand.0, GROUND_TOP as f32 + 1.3, stand.1);
    app.simulation.set_camera_mode(CameraMode::FirstPerson);
    app.simulation.set_position_yaw_pitch(spawn, 0.0, 0.0);
    app.physics.spawn_player(spawn);
    tick_loop().step(&mut app, SETTLE_TICKS);
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let feet = pawn_feet(&app);
    assert!(
        (feet.y - GROUND_TOP as f32).abs() < 0.1,
        "the pawn settles on the ground: feet {feet}"
    );
    app
}

/// Where the pawn's feet are: the capsule centre less its half height.
pub(crate) fn pawn_feet(app: &App) -> Vec3 {
    app.simulation.position() - Vec3::Y * flagstone_game::jobs::EYE_HEIGHT
}

/// The pawn's character as the physics world holds it.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the fixture spawns the pawn"))
        .expect("the pawn resolves")
}

/// Whether the pawn's character stands on the ground.
pub(crate) fn pawn_grounded(app: &App) -> bool {
    pawn_state(app).grounded
}

/// Runs one tick at a time until `done` holds after a tick; the ticks run, or `None` when
/// `limit` ticks were not enough.
pub(crate) fn run_until(
    app: &mut App,
    ticks: &mut HeadlessLoop<App>,
    limit: u32,
    mut done: impl FnMut(&App) -> bool,
) -> Option<u32> {
    for run in 1..=limit {
        ticks.step(app, 1);
        if done(app) {
            return Some(run);
        }
    }
    None
}

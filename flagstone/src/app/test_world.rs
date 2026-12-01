//! A strategy-view world over real terrain, meshes and physics for tests that run ticks.
//!
//! Flat ground 4 blocks thick (its top face at y = 4) spans x 0..32 and z 0..16; the pawn
//! stands at [`SPAWN`] facing +Z. With a rise, the blocks of x 11..=14 stand one block higher.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::{IVec3, Vec3};

/// The capsule centre of the pawn at the start, a hair above the ground at x = 8.5, z = 8.5.
pub(crate) const SPAWN: Vec3 = Vec3::new(8.5, 5.2, 8.5);

/// A playing strategy view of the ground, the pawn spawned on it.
pub(crate) fn strategy_world(rise: bool) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app
        .light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut();
    grid.mutator()
        .fill_region(IVec3::ZERO, IVec3::new(31, 3, 15), 1);
    if rise {
        grid.mutator()
            .fill_region(IVec3::new(11, 4, 0), IVec3::new(14, 4, 15), 1);
    }
    let chunks: Vec<VoxelChunk> = (0..2)
        .map(|x| VoxelChunk::from_grid_lod(grid, IVec3::new(x, 0, 0), 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    app.simulation.set_position_yaw_pitch(SPAWN, 0.0, 0.0);
    app.simulation.look_at(SPAWN);
    app.physics.spawn_player(SPAWN);
    app
}

/// Replaces the block at `pos` with ground that yields `resource` and marks it for mining.
pub(crate) fn mark_block(app: &mut App, pos: [i32; 3], resource: Option<u32>) {
    app.light_system
        .as_mut()
        .expect("App starts with a light system")
        .grid_mut()
        .mutator()
        .place(BlockPos::from_array(pos), 1, resource);
    app.colony.marks.toggle(pos);
}

pub(crate) fn is_solid(app: &App, pos: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("App starts with a light system")
        .grid()
        .is_solid_at(BlockPos::from_array(pos))
}

/// Runs `ticks` ticks of the game.
pub(crate) fn run_ticks(app: &mut App, ticks: u32) {
    moho_app::HeadlessLoop::<App>::new(moho_app::LoopConfig::new(flagstone_game::TICK_HZ))
        .step(app, ticks);
}

/// The state of the pawn's physics character.
pub(crate) fn character(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

/// The distance between two points ignoring height.
pub(crate) fn flat_distance(a: Vec3, b: Vec3) -> f32 {
    glam::Vec2::new(a.x - b.x, a.z - b.z).length()
}

/// The number of mining-mark markers the next frame would draw.
pub(crate) fn mark_markers(app: &mut App) -> usize {
    app.designation_markers
        .sync(&app.colony.marks, app.scene.markers_mut());
    app.scene.markers_mut().draws(Vec3::ZERO).fills.len()
}

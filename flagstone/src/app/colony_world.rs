//! Test fixture: a playing strategy-view app over flat smooth ground with the real grid,
//! chunk meshes and physics, and the pawn standing on it.

use crate::App;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk, VoxelGrid};
use glam::{IVec3, Vec3};

/// Ground blocks fill `y` in `0..GROUND_BLOCKS`, so the surface is at this height.
pub(crate) const FLOOR_TOP: f32 = 2.0;
/// Half the pawn's height: the capsule centre is this far above its feet.
pub(crate) const EYE_HEIGHT: f32 = 1.15;
/// Where the pawn starts: on the ground, resting, facing +Z.
pub(crate) const PAWN_START: Vec3 = Vec3::new(8.5, FLOOR_TOP + EYE_HEIGHT + 0.01, 8.5);

const GROUND_BLOCKS: i32 = 2;
const GROUND_SIZE: i32 = 32;

/// A playing app in the strategy view over a `GROUND_SIZE` square of smooth ground, with
/// `extra` applied to the grid before the chunks are meshed, and the pawn at [`PAWN_START`].
pub(crate) fn colony_world(extra: impl FnOnce(&mut VoxelGrid)) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let chunks: Vec<VoxelChunk> = {
        let grid = app
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut();
        for x in 0..GROUND_SIZE {
            for z in 0..GROUND_SIZE {
                for y in 0..GROUND_BLOCKS {
                    grid.mutator().place(BlockPos::new(x, y, z), 1, None);
                }
            }
        }
        extra(grid);
        let positions: Vec<IVec3> = grid.chunk_positions().collect();
        positions
            .into_iter()
            .map(|pos| VoxelChunk::from_grid_lod(grid, pos, 0))
            .collect()
    };
    for chunk in chunks {
        crate::app::world_geometry::insert_chunk(&mut app, chunk);
    }
    app.physics.spawn_player(PAWN_START);
    app.simulation.set_position_yaw_pitch(PAWN_START, 0.0, 0.0);
    app
}

/// The pawn's physics character.
pub(crate) fn pawn_state(app: &App) -> moho_physics::CharacterState {
    let handle = app.physics.player.expect("the pawn was spawned");
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(handle)
        .expect("the pawn exists")
}

/// Whether the grid holds a block at `pos`.
pub(crate) fn solid(app: &App, pos: [i32; 3]) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(BlockPos::from_array(pos))
}

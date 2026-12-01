//! A strategy-view world with ground to walk on and one block to dig, for the tests of the
//! pawn's own mining.

use crate::App;
use crate::app::world_geometry::insert_chunk;
use crate::game_state::GameState;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::Vec3;

/// The y of the top layer of ground blocks: feet stand on `GROUND_TOP + 1`.
pub(crate) const GROUND_TOP: i32 = 3;

/// The capsule centre's height above the feet.
const CENTRE_ABOVE_FEET: f32 = 1.15;

/// Ground over blocks x `0..32`, y `0..=GROUND_TOP`, z `0..16`, meshed with colliders, in the
/// strategy view while playing. `target` (a block of the top layer) is plain or carries
/// `resource`. With `rise`, a one-block-high plateau runs across x `12..=15`.
pub(crate) fn strategy_world(rise: bool, target: BlockPos, resource: Option<u32>) -> App {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    app.simulation.set_camera_mode(CameraMode::Isometric);
    let grid = app.light_system.as_mut().expect("light system").grid_mut();
    grid.mutator()
        .fill_region(BlockPos::new(0, 0, 0), BlockPos::new(31, GROUND_TOP, 15), 0);
    if rise {
        grid.mutator().fill_region(
            BlockPos::new(12, GROUND_TOP + 1, 0),
            BlockPos::new(15, GROUND_TOP + 1, 15),
            0,
        );
    }
    grid.mutator().place(target, 1, resource);
    let chunks: Vec<VoxelChunk> = (0..2)
        .map(|x| VoxelChunk::from_grid_lod(grid, BlockPos::new(x, 0, 0), 0))
        .collect();
    for chunk in chunks {
        insert_chunk(&mut app, chunk);
    }
    app
}

/// Puts the pawn on the ground at `(x, z)`, a hair above it, facing +Z, in the simulation and
/// the physics world alike.
pub(crate) fn spawn_pawn_at(app: &mut App, x: f32, z: f32) {
    let centre = Vec3::new(x, GROUND_TOP as f32 + 1.0 + CENTRE_ABOVE_FEET + 0.02, z);
    app.physics.spawn_player(centre);
    app.simulation.set_position_yaw_pitch(centre, 0.0, 0.0);
}

/// The pawn's body as the physics world has it.
pub(crate) fn pawn_body(app: &App) -> moho_physics::CharacterState {
    app.physics
        .world
        .as_ref()
        .expect("physics world")
        .character(app.physics.player.expect("the pawn is spawned"))
        .expect("the pawn resolves")
}

/// Whether `pos` holds a block.
pub(crate) fn is_solid(app: &App, pos: BlockPos) -> bool {
    app.light_system
        .as_ref()
        .expect("light system")
        .grid()
        .is_solid_at(pos)
}

/// The centre of the block at `pos`.
pub(crate) fn block_centre(pos: BlockPos) -> Vec3 {
    pos.as_vec3() + Vec3::splat(0.5)
}

/// The horizontal distance between two points.
pub(crate) fn flat_distance(a: Vec3, b: Vec3) -> f32 {
    glam::Vec2::new(a.x - b.x, a.z - b.z).length()
}

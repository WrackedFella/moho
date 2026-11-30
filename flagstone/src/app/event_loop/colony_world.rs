//! A strategy-view world for the tests of the colony's pawn: ground to walk on, with the
//! chunk meshes and physics colliders the running game has, the pawn standing on it.

use crate::App;
use crate::app::event_loop::frame_processor::FrameProcessor;
use crate::game_state::GameState;
use flagstone_game::TICK_HZ;
use flagstone_game::controller::CameraMode;
use flagstone_voxel::{BlockPos, VoxelChunk};
use glam::Vec3;
use moho_app::{HeadlessLoop, LoopConfig};

pub(crate) const DT: f32 = 1.0 / TICK_HZ as f32;

/// Height of the ground's surface: its blocks fill y = 0 and y = 1 over `0..GROUND_SIZE`.
pub(crate) const SURFACE: i32 = 2;
pub(crate) const GROUND_SIZE: i32 = 32;

/// The cell the pawn starts in, facing +Z.
pub(crate) const START: [i32; 2] = [4, 10];

/// Half the capsule's height: the capsule centre is this far above the feet.
const CENTRE_ABOVE_FEET: f32 = 1.15;

/// How long a test lets the pawn work before giving up, in ticks.
pub(crate) const PATIENCE: u32 = 900;

pub(crate) struct ColonyWorld {
    pub app: App,
    sim: HeadlessLoop<App>,
}

/// Ground, plus `extra` blocks (position and resource) on top of it, the pawn on the ground
/// at [`START`] in the strategy view, settled and not yet working.
pub(crate) fn colony_world(extra: &[([i32; 3], Option<u32>)]) -> ColonyWorld {
    let mut app = App::headless();
    app.game_state = GameState::Playing;
    {
        let grid = app
            .light_system
            .as_mut()
            .expect("App starts with a light system")
            .grid_mut();
        for x in 0..GROUND_SIZE {
            for z in 0..GROUND_SIZE {
                for y in 0..SURFACE {
                    grid.mutator().place(BlockPos::new(x, y, z), 1, None);
                }
            }
        }
        for &([x, y, z], resource) in extra {
            grid.mutator().place(BlockPos::new(x, y, z), 1, resource);
        }
    }
    let chunks: Vec<VoxelChunk> = {
        let grid = app.light_system.as_ref().expect("light system").grid();
        grid.chunk_positions()
            .map(|pos| VoxelChunk::from_grid_hybrid(grid, pos))
            .collect()
    };
    for chunk in chunks {
        crate::app::world_geometry::insert_chunk(&mut app, chunk);
    }

    let above = Vec3::new(
        START[0] as f32 + 0.5,
        SURFACE as f32 + CENTRE_ABOVE_FEET + 0.3,
        START[1] as f32 + 0.5,
    );
    app.simulation.set_camera_mode(CameraMode::FirstPerson);
    app.simulation.set_position_yaw_pitch(above, 0.0, 0.0);
    app.physics.spawn_player(above);
    let settle = FrameProcessor::new();
    for _ in 0..90 {
        settle.update_game_state(&mut app, DT);
    }
    app.simulation.set_camera_mode(CameraMode::Isometric);

    ColonyWorld {
        app,
        sim: HeadlessLoop::new(LoopConfig::new(TICK_HZ)),
    }
}

impl ColonyWorld {
    pub(crate) fn tick(&mut self) {
        self.sim.step(&mut self.app, 1);
    }

    pub(crate) fn tick_for(&mut self, ticks: u32) {
        self.sim.step(&mut self.app, ticks);
    }

    /// Ticks until `done` holds, at most [`PATIENCE`] times; the ticks it took, `None` if it
    /// never held.
    pub(crate) fn run_until(&mut self, done: impl Fn(&Self) -> bool) -> Option<u32> {
        for tick in 0..PATIENCE {
            if done(self) {
                return Some(tick);
            }
            self.tick();
        }
        done(self).then_some(PATIENCE)
    }

    pub(crate) fn mark(&mut self, block: [i32; 3]) {
        self.app.colony.marks.toggle(block);
    }

    pub(crate) fn is_solid(&self, block: [i32; 3]) -> bool {
        self.app
            .light_system
            .as_ref()
            .expect("light system")
            .grid()
            .is_solid_at(BlockPos::from_array(block))
    }

    /// The pawn's physics character: its capsule centre is the eye.
    pub(crate) fn pawn(&self) -> moho_physics::CharacterState {
        let handle = self.app.physics.player.expect("the pawn was spawned");
        self.app
            .physics
            .world
            .as_ref()
            .expect("physics world")
            .character(handle)
            .expect("the pawn exists")
    }

    pub(crate) fn eye_to(&self, block: [i32; 3]) -> f32 {
        let centre = BlockPos::from_array(block).as_vec3() + Vec3::splat(0.5);
        self.pawn().position.distance(centre)
    }
}

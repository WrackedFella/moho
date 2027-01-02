//! Scatter stays out of the level's solid geometry, and only out of that: a slab over the
//! grass cuts the clumps under it, water over the grass cuts none.

use glam::Vec3;
use moho_app::GameClock;
use moho_core::content::{ContentRoots, Definitions, load_kind};
use moho_input::bindings::ActionBindings;
use moho_level::ScatterRule;
use moho_physics::CharacterCommand;
use moho_render_api::{ReflectiveKind, WaterLook, WorldMesh};

use super::test_fixtures::tick_with;
use super::*;
use crate::arena::Arena;
use crate::content_root;
use crate::test_support::{arena_with, mag, placeholder_assets, rifle_from, test_config};

/// Where the player stands: on the grass, in the one cell the level covers.
const SPAWN: Vec3 = Vec3::new(8.0, 0.0, 12.0);

/// The grass is the square `0..16` on X and Z, at height 0: exactly one placement cell.
const GRASS_SIDE: f32 = 16.0;

/// The slab's footprint on X and Z, clear of the player. Its top is 5 cm over the grass, far
/// under any clump, and its underside is buried in the ground.
const SLAB_FOOTPRINT: ((f32, f32), (f32, f32)) = ((9.0, 2.0), (13.0, 6.0));
const SLAB_TOP: f32 = 0.05;

fn shipped_rules() -> Definitions<ScatterRule> {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    load_kind::<ScatterRule>(&roots, "scatter").expect("the shipped scatter rules load")
}

fn grass_quad() -> WorldMesh {
    let corners = [
        [0.0, 0.0, 0.0],
        [GRASS_SIDE, 0.0, 0.0],
        [GRASS_SIDE, 0.0, GRASS_SIDE],
        [0.0, 0.0, GRASS_SIDE],
    ];
    WorldMesh::new(
        corners.to_vec(),
        vec![[0.0, 1.0, 0.0]; 4],
        vec![1.0; 4],
        vec![[1.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 2, 1, 0, 3, 2],
    )
    .expect("the grass quad is well formed")
}

/// The heights of a slab's underside and top over the grass.
#[derive(Copy, Clone)]
struct Slab {
    underside: f32,
    top: f32,
}

/// A slab buried in the ground and 5 cm over it.
const LOW_SLAB: Slab = Slab {
    underside: -0.5,
    top: SLAB_TOP,
};

/// A level of one grass square, with a slab over part of it and a water surface over all of
/// it when asked.
fn level(slab: Option<Slab>, water: bool) -> Arc<Arena> {
    let mut arena = Arc::unwrap_or_clone(arena_with(&[], SPAWN, &[], &[]));
    arena.meshes = vec![grass_quad()];
    arena.material_names = vec![Some("grass".to_owned())];
    if let Some(Slab { underside, top }) = slab {
        let ((x0, z0), (x1, z1)) = SLAB_FOOTPRINT;
        arena.meshes.push(crate::test_support::box_mesh(
            Vec3::new(x0, underside, z0),
            Vec3::new(x1, top, z1),
        ));
        arena.material_names.push(None);
    }
    if water {
        arena.water = vec![
            ReflectivePlane::new(
                ReflectiveKind::Water(WaterLook::default()),
                Vec3::new(GRASS_SIDE / 2.0, 0.3, GRASS_SIDE / 2.0),
                Vec3::Y,
                Vec3::Z,
                [GRASS_SIDE / 2.0, GRASS_SIDE / 2.0],
            )
            .expect("a valid water plane"),
        ];
    }
    Arc::new(arena)
}

fn scattered_game(arena: &Arc<Arena>) -> SearchlightGame {
    let mode = ArenaMode::without_waves(
        Arc::clone(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_named_arena(
            arena.meshes.clone(),
            &arena.material_names,
            &arena.dummy_spawns,
            &arena.mirrors,
            &arena.water,
        )
        .with_scatter(&shipped_rules(), arena, &placeholder_assets())
        .expect("the shipped scatter pieces load")
}

/// Collects the position of every piece the frames upload; the rest is ignored.
#[derive(Default)]
struct PieceRecorder {
    next_handle: u32,
    sets: u32,
    positions: Vec<Vec3>,
}

impl RendererBackend for PieceRecorder {
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn register_indexed_mesh(
        &mut self,
        _vertices: &[[f32; 3]],
        _normals: &[[f32; 3]],
        _ao: &[f32],
        _geometry_type: &[u32],
        _light_level: &[f32],
        _block_light_rgb: &[[f32; 3]],
        _sky_exposed: &[f32],
        _material: &[u32],
        _indices: &[u32],
    ) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn submit_frame(&mut self) {}
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
    fn update_lighting(&mut self, _lighting: LightingGpu) {}
    fn add_point_light(&mut self, _p: Vec3, _c: Vec3, _intensity: f32, _range: f32) -> u32 {
        0
    }
    fn remove_light(&mut self, _id: u32) -> bool {
        true
    }
    fn set_light_position(&mut self, _id: u32, _position: Vec3) {}
    fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
    fn set_shadow_quality(&mut self, quality: u8) -> u8 {
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
    fn register_instances(&mut self, instances: &[InstanceGpu]) -> u32 {
        self.positions.extend(instances.iter().map(|instance| {
            let column = instance.model[3];
            Vec3::new(column[0], column[1], column[2])
        }));
        self.sets += 1;
        self.sets
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, _set: u32, _range: std::ops::Range<u32>) {}
}

/// Where the clumps of `arena`'s grass stand, as a frame uploads them after the player has
/// turned a full circle.
fn clumps_drawn(arena: &Arc<Arena>) -> Vec<Vec3> {
    let mut game = scattered_game(arena);
    let mut renderer = PieceRecorder::default();
    let mut clock = GameClock::default();
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: std::f32::consts::TAU / 8.0,
            pitch_delta: -0.3,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..8 {
        tick_with(&mut game, &mut clock, &turn);
        let backend: &mut dyn RendererBackend = &mut renderer;
        let mut ctx = FrameContext::new(test_fixtures::TICK, &clock, Some(backend), None);
        game.frame(&mut ctx, test_fixtures::ALPHA);
    }
    renderer.positions
}

fn under_the_slab(at: Vec3) -> bool {
    let ((x0, z0), (x1, z1)) = SLAB_FOOTPRINT;
    at.x > x0 && at.x < x1 && at.z > z0 && at.z < z1
}

/// The clumps not under the slab, in a fixed order.
fn outside_the_slab(clumps: &[Vec3]) -> Vec<Vec3> {
    let mut outside: Vec<Vec3> = clumps
        .iter()
        .copied()
        .filter(|&at| !under_the_slab(at))
        .collect();
    outside.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.z.total_cmp(&b.z)));
    outside
}

#[test]
fn a_staged_level_draws_no_grass_under_a_low_slab() {
    let open = clumps_drawn(&level(None, false));
    let with_slab = clumps_drawn(&level(Some(LOW_SLAB), false));

    assert!(
        open.iter().any(|&at| under_the_slab(at)),
        "the open level grows no grass where the slab will be"
    );
    assert!(
        !with_slab.iter().any(|&at| under_the_slab(at)),
        "grass shows through the slab"
    );
    assert!(
        !outside_the_slab(&with_slab).is_empty(),
        "the slab left no grass at all"
    );
    assert_eq!(
        outside_the_slab(&with_slab),
        outside_the_slab(&open),
        "grass outside the slab changed"
    );
}

/// The highest point of the shipped grass clump at the rule's largest size: the height the
/// game must measure from the real model.
fn tallest_clump() -> f32 {
    let rules = shipped_rules();
    let grass = rules.require("grass").expect("the `grass` rule");
    let model = &grass.pieces()[0].model;
    let path = placeholder_assets()
        .resolve(std::path::Path::new(model))
        .expect("the clump model resolves");
    let loaded = moho_level::load_model(&path).expect("the clump model loads");
    let highest = loaded
        .placements(glam::Affine3A::IDENTITY)
        .flat_map(|(index, transform)| {
            loaded.meshes()[index]
                .mesh
                .positions()
                .iter()
                .map(move |corner| transform.transform_point3(Vec3::from(*corner)).y)
                .collect::<Vec<_>>()
        })
        .fold(f32::MIN, f32::max);
    highest * *grass.size().end()
}

#[test]
fn a_slab_cuts_the_real_clump_model_only_when_under_its_highest_vertex() {
    let tallest = tallest_clump();
    let open = clumps_drawn(&level(None, false));
    assert!(tallest > 0.1, "the clump model is only {tallest} m tall");
    assert!(
        open.iter().any(|&at| under_the_slab(at)),
        "the open level grows no grass where the slab will be"
    );
    let slab_at = |underside: f32| Slab {
        underside,
        top: underside + 0.1,
    };

    let above = clumps_drawn(&level(Some(slab_at(tallest + 0.01)), false));
    let below = clumps_drawn(&level(Some(slab_at(tallest - 0.01)), false));

    let sorted = |clumps: &[Vec3]| {
        let mut all = clumps.to_vec();
        all.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.z.total_cmp(&b.z)));
        all
    };
    assert_eq!(
        sorted(&above),
        sorted(&open),
        "a slab just above the tallest clump cut some"
    );
    assert!(
        !below.iter().any(|&at| under_the_slab(at)),
        "a slab just under the tallest clump leaves grass under it"
    );
    assert_eq!(
        outside_the_slab(&below),
        outside_the_slab(&open),
        "grass outside the slab changed"
    );
}

#[test]
fn water_over_the_ground_cuts_nothing() {
    let dry = clumps_drawn(&level(None, false));
    let wet = clumps_drawn(&level(None, true));

    assert!(!dry.is_empty(), "the level grows no grass");
    assert_eq!(wet, dry, "the water cut or moved grass");
}

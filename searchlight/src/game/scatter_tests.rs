//! Scatter is presentation: the fixture level's pieces change nothing the sim does, and the
//! rule places them on the grass alone.

use glam::Vec3;
use moho_app::GameClock;
use moho_core::content::{ContentRoots, Definitions, load_kind};
use moho_input::bindings::ActionBindings;
use moho_level::{ScatterField, ScatterRule, ScatterSurface};
use moho_physics::CharacterCommand;

use super::test_fixtures::tick_with;
use super::*;
use crate::arena::Arena;
use crate::sim::Feedback;
use crate::test_support::{mag, placeholder_assets, rifle_from, test_config};
use crate::{assets_root, content_root};

const FIXTURE: &str = "scatter_field.glb";

fn shipped_rules() -> Definitions<ScatterRule> {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    load_kind::<ScatterRule>(&roots, "scatter").expect("the shipped scatter rules load")
}

fn fixture_arena() -> Arc<Arena> {
    let (level, markers) = crate::arena::load(&assets_root().join(FIXTURE))
        .unwrap_or_else(|error| panic!("{FIXTURE}: {error}"));
    Arc::new(Arena::from_level(&level, &markers, Vec::new()).expect("the fixture level builds"))
}

/// A game on the fixture level, with its scatter drawn or not.
fn fixture_game(arena: &Arc<Arena>, scattered: bool) -> SearchlightGame {
    let mode = ArenaMode::without_waves(
        Arc::clone(arena),
        test_config(rifle_from(mag(30, 30)), vec![]),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_named_arena(
        arena.meshes.clone(),
        &arena.material_names,
        &arena.dummy_spawns,
        &arena.mirrors,
        &arena.water,
    );
    if !scattered {
        return game;
    }
    game.with_scatter(&shipped_rules(), arena, &placeholder_assets())
        .expect("the fixture's scatter pieces load")
}

/// One tick's command of a scripted run: walking and turning, jumping now and then, firing
/// on a steady beat, the first tick looking down.
fn scripted(tick: usize) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            yaw_delta: if tick == 0 {
                0.0
            } else {
                (tick as f32 * 0.05).sin() * 0.02
            },
            pitch_delta: if tick == 0 { -0.3 } else { 0.0 },
            jump: tick.is_multiple_of(97),
            ..CharacterCommand::default()
        },
        fire: tick % 45 == 1,
        ..SearchlightCommand::default()
    }
}

fn impact_points(game: &SearchlightGame) -> Vec<Vec3> {
    game.sim()
        .pending_feedback()
        .iter()
        .filter_map(|feedback| match feedback {
            Feedback::Impact { point, .. } => Some(*point),
            _ => None,
        })
        .collect()
}

#[test]
fn scatter_changes_no_sim_state_over_600_ticks() {
    let arena = fixture_arena();
    let mut plain = fixture_game(&arena, false);
    let mut scattered = fixture_game(&arena, true);
    let (mut plain_clock, mut scattered_clock) = (GameClock::default(), GameClock::default());
    let start = plain.sim().player().position;
    let mut impacts = 0;

    for tick in 0..600 {
        let command = scripted(tick);
        tick_with(&mut plain, &mut plain_clock, &command);
        tick_with(&mut scattered, &mut scattered_clock, &command);

        assert_eq!(
            scattered.sim().player(),
            plain.sim().player(),
            "player state differs at tick {tick}"
        );
        assert_eq!(
            scattered.sim().pending_feedback(),
            plain.sim().pending_feedback(),
            "feedback differs at tick {tick}"
        );
        assert_eq!(
            scattered.sim().eye_height(),
            plain.sim().eye_height(),
            "eye height differs at tick {tick}"
        );
        impacts += impact_points(&plain).len();
    }

    assert!(
        plain.sim().player().position.distance(start) > 5.0,
        "the scripted run never moved the player"
    );
    assert!(impacts > 0, "the scripted run never landed a shot");
}

/// The field the fixture's grass rule lays over the arena's surfaces, as the game builds it.
fn grass_field(arena: &Arena, grass: &ScatterRule) -> ScatterField {
    let surfaces = arena
        .meshes
        .iter()
        .zip(&arena.material_names)
        .enumerate()
        .map(|(index, (mesh, name))| ScatterSurface {
            key: index as u32,
            mesh,
            material: name.as_deref().unwrap_or(""),
        });
    ScatterField::new(surfaces, [("grass", grass)], SCATTER_SEED, 1.0)
}

/// How far from the line of a shot a clump's centre can be and still be in its way.
const CLUMP_REACH: f32 = 0.75;

fn distance_to_segment(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let along = to - from;
    let t = ((point - from).dot(along) / along.length_squared()).clamp(0.0, 1.0);
    point.distance(from + along * t)
}

/// The height of the fixture's grass plane, read from the level's grass meshes.
fn grass_plane_y(arena: &Arena) -> f32 {
    let heights: Vec<f32> = triangles_of(arena, "grass")
        .iter()
        .flatten()
        .map(|corner| corner.y)
        .collect();
    let (low, high) = heights
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(*y), hi.max(*y)));
    assert!(!heights.is_empty(), "the fixture has no grass surface");
    assert!(high - low < 0.01, "the grass is not flat: {low} to {high}");
    low
}

#[test]
fn a_shot_through_a_piece_hits_the_ground_it_hits_without_scatter() {
    let arena = fixture_arena();
    let rules = shipped_rules();
    let field = grass_field(&arena, rules.require("grass").expect("the `grass` rule"));
    let mut plain = fixture_game(&arena, false);
    let mut scattered = fixture_game(&arena, true);
    let (mut plain_clock, mut scattered_clock) = (GameClock::default(), GameClock::default());
    let (mut plain_hits, mut scattered_hits) = (Vec::new(), Vec::new());
    let eye = arena.player_spawn + Vec3::Y * plain.sim().eye_height();

    for tick in 0..120 {
        let command = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: if tick == 0 { -0.3 } else { 0.0 },
                ..CharacterCommand::default()
            },
            fire: tick == 1,
            ..SearchlightCommand::default()
        };
        tick_with(&mut plain, &mut plain_clock, &command);
        tick_with(&mut scattered, &mut scattered_clock, &command);
        plain_hits.extend(impact_points(&plain));
        scattered_hits.extend(impact_points(&scattered));
    }

    assert!(
        !plain_hits.is_empty(),
        "the shot at the ground never landed"
    );
    assert_eq!(scattered_hits, plain_hits);
    let ground = grass_plane_y(&arena);
    let placed: Vec<_> = field
        .place_all()
        .into_iter()
        .flat_map(|set| set.instances)
        .collect();
    for hit in &scattered_hits {
        assert!(
            (hit.y - ground).abs() < 0.05,
            "the shot struck {hit}, not the ground at y = {ground}"
        );
        assert!(
            placed
                .iter()
                .any(|piece| distance_to_segment(piece.position, eye, *hit) <= CLUMP_REACH),
            "no placed piece lies on the shot from {eye} to {hit}, so it went through none"
        );
    }
}

fn triangles_of(arena: &Arena, wanted: &str) -> Vec<[Vec3; 3]> {
    arena
        .meshes
        .iter()
        .zip(&arena.material_names)
        .filter(|(_, name)| name.as_deref() == Some(wanted))
        .flat_map(|(mesh, _)| {
            let positions = mesh.positions();
            mesh.indices()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|corners| corners.map(|i| Vec3::from(positions[i as usize])))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn area_xz(triangle: &[Vec3; 3]) -> f32 {
    let [a, b, c] = *triangle;
    ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs() / 2.0
}

/// Whether `point` is within `margin` metres of the triangle's footprint, or inside it.
fn covers_xz(triangle: &[Vec3; 3], point: Vec3, margin: f32) -> bool {
    let [a, b, c] = *triangle;
    let side = |p: Vec3, q: Vec3| (q.x - p.x) * (point.z - p.z) - (q.z - p.z) * (point.x - p.x);
    let signs = [side(a, b), side(b, c), side(c, a)];
    let slack = margin * (b - a).length().max((c - b).length()).max((a - c).length());
    signs.iter().all(|s| *s >= -slack) || signs.iter().all(|s| *s <= slack)
}

#[test]
fn the_fixture_rule_places_pieces_on_the_grass_only() {
    let arena = fixture_arena();
    let rules = shipped_rules();
    let grass = rules
        .require("grass")
        .expect("the shipped rules name `grass`");
    let field = grass_field(&arena, grass);
    let grass_triangles = triangles_of(&arena, grass.material());
    let stone_triangles = triangles_of(&arena, "stone");
    assert!(
        !grass_triangles.is_empty(),
        "the fixture has no grass surface"
    );
    assert!(!stone_triangles.is_empty(), "the fixture has no stone path");

    let placed: Vec<_> = field
        .place_all()
        .into_iter()
        .flat_map(|set| set.instances)
        .collect();

    let grass_area: f32 = grass_triangles.iter().map(area_xz).sum();
    let expected = grass_area * grass.density();
    assert!(
        (placed.len() as f32 - expected).abs() < expected * 0.1,
        "{} pieces placed, about {expected} expected over {grass_area} m2 of grass",
        placed.len()
    );
    for instance in placed.iter().step_by(10) {
        let at = instance.position;
        assert!(
            grass_triangles.iter().any(|t| covers_xz(t, at, 0.01)),
            "a piece at {at} is on no grass"
        );
        assert!(
            !stone_triangles.iter().any(|t| covers_xz(t, at, -0.01)),
            "a piece at {at} stands on the stone path"
        );
    }
}

#[test]
fn a_rule_naming_a_missing_piece_model_is_a_setup_error_naming_the_model() {
    let content = tempfile::tempdir().unwrap();
    std::fs::write(
        content.path().join("scatter.toml"),
        "[grass]\nmaterial = \"grass\"\ndensity = 4.0\npieces = [{ model = \"scatter/no_such_piece.glb\" }]\n",
    )
    .unwrap();
    let roots = ContentRoots::base(content.path()).expect("a content folder");
    let rules = load_kind::<ScatterRule>(&roots, "scatter").expect("the rule parses");
    let arena = crate::test_support::arena_with(&[], Vec3::ZERO, &[], &[]);
    let game = test_fixtures::game();

    let error = game
        .with_scatter(&rules, &arena, &placeholder_assets())
        .expect_err("a piece model that is in no asset folder cannot be set up");

    assert!(
        error.model.contains("no_such_piece.glb"),
        "the error names `{}`, not the missing model",
        error.model
    );
}

/// Counts the retained sets and draws a game's frames submit; the rest is ignored.
#[derive(Default)]
struct RetainedRenderer {
    next_handle: u32,
    uploaded_sets: usize,
    retained_draws: usize,
}

impl RendererBackend for RetainedRenderer {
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
    fn register_instances(&mut self, _instances: &[InstanceGpu]) -> u32 {
        self.uploaded_sets += 1;
        self.uploaded_sets as u32
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, _set: u32, _range: std::ops::Range<u32>) {
        self.retained_draws += 1;
    }
}

/// Turns `game` through a full circle in eighths, drawing a frame at each heading, and
/// returns what the frames submitted.
fn frames_all_round(game: &mut SearchlightGame) -> RetainedRenderer {
    let mut renderer = RetainedRenderer::default();
    let mut clock = GameClock::default();
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: std::f32::consts::TAU / 8.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    for _ in 0..8 {
        tick_with(game, &mut clock, &turn);
        let backend: &mut dyn RendererBackend = &mut renderer;
        let mut ctx = FrameContext::new(test_fixtures::TICK, &clock, Some(backend), None);
        game.frame(&mut ctx, test_fixtures::ALPHA);
    }
    renderer
}

#[test]
fn a_game_built_with_scatter_draws_retained_pieces_and_one_without_draws_none() {
    let arena = fixture_arena();
    let mut scattered = fixture_game(&arena, true);
    let mut plain = fixture_game(&arena, false);

    let with = frames_all_round(&mut scattered);
    let without = frames_all_round(&mut plain);

    assert!(with.uploaded_sets > 0, "no cell of pieces was uploaded");
    assert!(
        with.retained_draws > 0,
        "no piece was submitted for drawing"
    );
    assert_eq!(
        (without.uploaded_sets, without.retained_draws),
        (0, 0),
        "the level without its scatter rule draws no pieces"
    );
}

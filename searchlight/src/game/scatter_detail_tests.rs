//! The Graphics page's Scatter detail row, from the menu to the pieces the next frame draws.

use glam::Vec3;
use moho_app::GameClock;
use moho_core::content::{ContentRoots, Definitions, load_kind};
use moho_core::prefs::Prefs;
use moho_input::bindings::ActionBindings;
use moho_level::ScatterRule;
use moho_physics::CharacterCommand;
use moho_ui_shell::EngineSetting;

use super::test_fixtures::{
    choose_page, focus_apply, focus_engine_row, press_keys, staged_settings, tick_with,
};
use super::*;
use crate::arena::Arena;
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
    Arc::new(Arena::from_level(&level, &markers).expect("the fixture level builds"))
}

/// A playing game on the fixture level with its scatter drawn and `prefs` saved under `dir`.
fn scattered_game(arena: &Arc<Arena>, dir: &tempfile::TempDir, prefs: Prefs) -> SearchlightGame {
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
        .expect("the fixture's scatter pieces load")
        .with_debug_settings(DebugSettings::new(
            prefs,
            dir.path().join("searchlight.ini"),
        ))
}

/// Counts the pieces each frame submits for drawing; the rest is ignored.
#[derive(Default)]
struct PieceCounter {
    next_handle: u32,
    /// The size of each uploaded set, in upload order (set `n` is entry `n - 1`).
    set_sizes: Vec<usize>,
    /// This frame's draws as (set, pieces drawn).
    draws_this_frame: Vec<(u32, u32)>,
}

impl PieceCounter {
    fn pieces(&self) -> u32 {
        self.draws_this_frame
            .iter()
            .map(|&(_, pieces)| pieces)
            .sum()
    }
}

impl RendererBackend for PieceCounter {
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
        self.draws_this_frame.clear();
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
        self.set_sizes.push(instances.len());
        u32::try_from(self.set_sizes.len()).expect("few sets")
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, set: u32, range: std::ops::Range<u32>) {
        self.draws_this_frame.push((set, range.end - range.start));
    }
}

/// What the row did: the value it staged and the pieces drawn two frames after Apply.
struct Outcome {
    staged: u32,
    saved: u32,
    pieces: u32,
}

/// A game with `prefs` that has looked down at the grass.
fn game_looking_at_the_grass(
    arena: &Arc<Arena>,
    dir: &tempfile::TempDir,
    prefs: Prefs,
) -> (SearchlightGame, GameClock) {
    let mut game = scattered_game(arena, dir, prefs);
    let mut clock = GameClock::default();
    let look_down = SearchlightCommand {
        movement: CharacterCommand {
            pitch_delta: -0.3,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look_down);
    (game, clock)
}

/// Draws two frames, so the settings queued by the game apply and the cells build.
fn two_frames(game: &mut SearchlightGame, clock: &GameClock) -> PieceCounter {
    let mut renderer = PieceCounter::default();
    for _ in 0..2 {
        let backend: &mut dyn RendererBackend = &mut renderer;
        let mut frame = FrameContext::new(test_fixtures::TICK, clock, Some(backend), None);
        game.frame(&mut frame, test_fixtures::ALPHA);
    }
    renderer
}

/// Looks down at the grass, pauses, opens Graphics, presses `keys` on the Scatter detail row (none
/// leaves it alone), applies and draws two frames.
fn through_the_graphics_page(arena: &Arc<Arena>, keys: &[Key]) -> Outcome {
    let dir = tempfile::tempdir().unwrap();
    let (mut game, clock) = game_looking_at_the_grass(arena, &dir, Prefs::default());
    let mut ctx = EventContext::new(&clock, None, None);
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    press_keys(&mut game, &mut ctx, &[Key::ArrowDown, Key::Enter]);
    choose_page(&mut game, &mut ctx, "Graphics");
    if !keys.is_empty() {
        focus_engine_row(&game, EngineSetting::ScatterDetail);
        press_keys(&mut game, &mut ctx, keys);
    }
    let staged = staged_settings(&game).scatter_quality;
    focus_apply(&game);
    press_keys(&mut game, &mut ctx, &[Key::Enter]);

    let saved = game
        .debug_settings
        .as_ref()
        .expect("the game holds debug settings")
        .prefs()
        .scatter_quality();
    let renderer = two_frames(&mut game, &clock);
    Outcome {
        staged,
        saved,
        pieces: renderer.pieces(),
    }
}

#[test]
fn a_saved_low_scatter_detail_draws_fewer_pieces_on_the_first_frames_without_the_menu() {
    let arena = fixture_arena();
    let pieces_with = |quality| {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_scatter_quality(quality);
        let (mut game, clock) = game_looking_at_the_grass(&arena, &dir, prefs);
        two_frames(&mut game, &clock).pieces()
    };

    let (default, low) = (pieces_with(3), pieces_with(1));

    assert!(low > 0, "Low draws no scatter at all");
    assert!(
        low < default,
        "saved Low draws {low} pieces, the default {default}"
    );
}

#[test]
fn the_game_places_the_field_at_the_densest_level_and_draws_half_of_it_at_high() {
    let arena = fixture_arena();
    let rules = shipped_rules();
    let surfaces = arena
        .meshes
        .iter()
        .zip(&arena.material_names)
        .enumerate()
        .map(|(index, (mesh, name))| moho_level::ScatterSurface {
            key: index as u32,
            mesh,
            material: name.as_deref().unwrap_or(""),
        });
    let rules: Vec<_> = rules.iter().collect();
    let field = moho_level::ScatterField::new(
        surfaces,
        rules.iter().copied(),
        SCATTER_SEED,
        moho_renderer::ScatterDetail::PLACED_DENSITY_SCALE,
    );
    let placed_sizes: std::collections::BTreeSet<usize> = field
        .cells()
        .flat_map(|cell| field.place_cell(cell))
        .map(|set| set.instances.len())
        .collect();
    let dir = tempfile::tempdir().unwrap();
    let (mut game, clock) = game_looking_at_the_grass(&arena, &dir, Prefs::default());

    let renderer = two_frames(&mut game, &clock);

    let drawn_sets = &renderer.draws_this_frame;
    assert!(!drawn_sets.is_empty(), "the view at High shows no scatter");
    let (mut drawn, mut placed) = (0.0_f32, 0.0_f32);
    for &(set, pieces) in drawn_sets {
        let size = renderer.set_sizes[set as usize - 1];
        assert!(
            placed_sizes.contains(&size),
            "a built cell of {size} pieces is not one the densest placement makes"
        );
        drawn += pieces as f32;
        placed += size as f32;
    }
    assert!(
        (drawn / placed - 0.5).abs() < 0.1,
        "High draws {drawn} of {placed} placed pieces, not about half"
    );
}

#[test]
fn the_graphics_page_row_sets_scatter_detail() {
    let arena = fixture_arena();

    let untouched = through_the_graphics_page(&arena, &[]);
    assert!(untouched.pieces > 0, "the view at High shows no scatter");
    let low = through_the_graphics_page(&arena, &[Key::ArrowLeft, Key::ArrowLeft]);
    let ultra = through_the_graphics_page(&arena, &[Key::ArrowRight]);

    assert_eq!(
        (untouched.staged, low.staged, ultra.staged),
        (3, 1, 4),
        "the row stages High, Low and Ultra"
    );
    assert_eq!((untouched.saved, low.saved, ultra.saved), (3, 1, 4));
    assert!(low.pieces > 0, "Low draws no scatter at all");
    assert!(
        low.pieces < untouched.pieces,
        "Low draws {} pieces, High {}",
        low.pieces,
        untouched.pieces
    );
    assert!(
        untouched.pieces < ultra.pieces,
        "High draws {} pieces, Ultra {}",
        untouched.pieces,
        ultra.pieces
    );
}

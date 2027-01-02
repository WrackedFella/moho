//! What the player sees on a ladder: no rifle in hand, so no gun drawn, no weapon panel rows and
//! no crosshair bars, the body still standing in the observer view, and no aim zoom.
//!
//! The ladder and the tower are those of the sim's ladder tests: a player at the bottom stands
//! 1.1 m from the rungs facing them.

use moho_app::GameClock;
use moho_input::bindings::ActionBindings;

use super::test_fixtures::*;
use super::*;
use crate::fp_body::HeldModels;
use crate::ladder::Ladder;
use crate::test_support::{arena_with, mag, measured_gaits, rifle_from, test_config, with_ladders};

const AT_BOTTOM: Vec3 = Vec3::new(0.0, 0.0, 3.9);
const PANEL_ROWS: [&str; 7] = [
    "Weapon: ",
    "Stage: ",
    "Progress: ",
    "Magazine: ",
    "Rounds: ",
    "Chamber: ",
    "Next: ",
];

/// A game with the held body whose player stands at the foot of a ladder, settled, holding the
/// rifle.
fn at_the_foot() -> (SearchlightGame, HeldModels, GameClock) {
    let models = held_models();
    let ladder = Ladder::new(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.0).expect("a tall ladder");
    let tower = (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 4.0, 9.0));
    let arena = with_ladders(arena_with(&[tower], AT_BOTTOM, &[], &[]), &[ladder]);
    let mode = ArenaMode::without_waves(arena, test_config(rifle_from(mag(30, 5)), vec![]))
        .with_player_body(Arc::clone(&models.body), measured_gaits(&models.body));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for _ in 0..90 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    assert!(game.sim().player().grounded, "the player never settled");
    (game, models, clock)
}

/// [`at_the_foot`] after the use press that gets on the ladder and the ticks getting on takes.
fn on_the_ladder() -> (SearchlightGame, HeldModels, GameClock) {
    let (mut game, models, mut clock) = at_the_foot();
    let press = SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &press);
    for _ in 0..120 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    assert_eq!(game.sim().on_ladder(), Some(0), "the player is not on it");
    (game, models, clock)
}

fn panel_on(game: &mut SearchlightGame) {
    type_into_console(game, "weaponpanel");
    game.command();
}

fn run_observer(game: &mut SearchlightGame) {
    type_into_console(game, "observer");
    game.command();
}

fn skinned_meshes_of(model: &moho_level::Model) -> usize {
    model
        .meshes()
        .iter()
        .filter(|mesh| mesh.skin.is_some())
        .count()
}

/// What one frame of a game showed.
struct Shown {
    /// The skinned draws: the player's body.
    skinned: usize,
    /// The plain textured draws: the rifle and its magazine.
    placed: usize,
    /// The vertices of the crosshair's mesh: four to a bar and four to a damage edge.
    crosshair: usize,
    /// The weapon panel's rows.
    rows: Vec<String>,
}

/// The texts the shell paints on a 1920 by 1080 window after the frame just drawn.
fn texts_painted(game: &SearchlightGame) -> Vec<String> {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect_text(&clipped.shape, &mut texts);
    }
    output.textures_delta.clear();
    texts.into_iter().map(|painted| painted.text).collect()
}

/// Draws a frame of `game` on `renderer`, which must be the one every earlier frame of it used.
fn shown_by(game: &mut SearchlightGame, renderer: &mut HeldRenderer) -> Shown {
    held_frame(game, renderer, 1.0);
    let crosshair = game
        .stage
        .crosshair
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .ui_frame([800, 600])
        .map_or(0, |frame| {
            frame.meshes.iter().map(|mesh| mesh.vertices.len()).sum()
        });
    let rows = texts_painted(game)
        .into_iter()
        .filter(|text| PANEL_ROWS.iter().any(|row| text.starts_with(row)))
        .collect();
    Shown {
        skinned: renderer.skinned.len(),
        placed: renderer.placed.len(),
        crosshair,
        rows,
    }
}

#[test]
fn a_ladder_hides_the_weapon_its_panel_rows_and_the_crosshair() {
    let (mut standing, _, _) = at_the_foot();
    let (mut climbing, _, _) = on_the_ladder();
    panel_on(&mut standing);
    panel_on(&mut climbing);

    let (mut floor_renderer, mut ladder_renderer) =
        (HeldRenderer::default(), HeldRenderer::default());

    let on_the_floor = shown_by(&mut standing, &mut floor_renderer);
    let on_a_ladder = shown_by(&mut climbing, &mut ladder_renderer);
    climbing.stage.show_hit_edge(Edge::Front);
    let hit = shown_by(&mut climbing, &mut ladder_renderer);

    assert!(on_the_floor.skinned > 0, "the floor draws no body");
    assert!(on_the_floor.placed > 0, "the floor draws no rifle");
    assert!(on_the_floor.crosshair > 0, "the floor draws no crosshair");
    assert!(!on_the_floor.rows.is_empty(), "the floor shows no panel");
    assert_eq!(on_a_ladder.skinned, 0, "a body is drawn in first person");
    assert_eq!(on_a_ladder.placed, 0, "a rifle is drawn in first person");
    assert_eq!(on_a_ladder.crosshair, 0, "the crosshair's bars are drawn");
    assert_eq!(on_a_ladder.rows, Vec::<String>::new(), "the panel has rows");
    assert_eq!(hit.crosshair, 4, "the damage edge goes with the bars");
}

#[test]
fn the_observer_view_keeps_the_body_without_the_gun() {
    let (mut standing, models, _) = at_the_foot();
    let (mut climbing, _, _) = on_the_ladder();
    run_observer(&mut standing);
    run_observer(&mut climbing);

    let on_the_floor = shown_by(&mut standing, &mut HeldRenderer::default());
    let on_a_ladder = shown_by(&mut climbing, &mut HeldRenderer::default());

    let meshes = skinned_meshes_of(&models.full_body);
    assert!(on_the_floor.placed > 0, "the observer draws no rifle");
    assert_eq!(
        on_a_ladder.skinned, meshes,
        "the observer's body is not drawn"
    );
    assert_eq!(on_a_ladder.placed, 0, "the observer's body holds a gun");
}

#[test]
fn aiming_on_a_ladder_does_not_zoom() {
    let (mut standing, _, _) = at_the_foot();
    let (mut climbing, _, _) = on_the_ladder();
    let mut renderer = ProjectionRenderer::default();
    let base = drawn_play_fov(&mut climbing, &mut renderer);

    hold_aim(&mut standing);
    standing.command();
    let zoomed = drawn_play_fov(&mut standing, &mut renderer);
    hold_aim(&mut climbing);
    climbing.command();
    let aimed = drawn_play_fov(&mut climbing, &mut renderer);

    assert!(zoomed < base - 1.0, "aiming on the floor did not zoom");
    assert!(
        (aimed - base).abs() < 1e-3,
        "aiming on a ladder zoomed from {base} to {aimed}"
    );
}

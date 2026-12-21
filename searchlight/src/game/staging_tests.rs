use moho_app::GameClock;
use moho_core::content::ContentRoots;
use moho_input::bindings::ActionBindings;

use super::test_fixtures::{
    HeldRenderer, HeldSkinned, held_frame, held_models, rows_to_affine, tick_with,
};
use super::*;
use crate::fp_body::Fist;
use crate::test_support::{arena_with, mag, rifle_from, test_config};
use crate::{TICK_HZ, content_root};

/// An enemy's tick count before the frame: long enough for it to be walking.
const WALKING_TICKS: u32 = TICK_HZ / 2;

/// One finger bone as the mannequin names it: `digit_<finger>_<depth>_<side>`.
fn finger_of(name: Option<&str>) -> Option<(bool, usize)> {
    let parts: Vec<&str> = name?.split('_').collect();
    let [digit, finger, depth, _side] = parts.as_slice() else {
        return None;
    };
    (*digit == "digit").then(|| (*finger == "thumb", depth.parse().expect("a joint depth")))
}

#[test]
fn an_enemy_body_draws_fists_like_the_player_body() {
    let models = held_models();
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let fist = Fist::load(&roots).expect("the shipped fist loads");
    let arena = arena_with(
        &[],
        Vec3::new(0.0, 0.0, -20.0),
        &[Vec3::new(3.0, 0.0, 4.0)],
        &[Vec3::new(13.0, 0.0, 4.0)],
    );
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.sight_range = 0.5;
    let mode = ArenaMode::without_waves(arena, config).with_enemy_body(
        Arc::clone(&models.full_body),
        crate::test_support::measured_gaits(&models.full_body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_held_body(models.clone())
        .with_fist(fist.clone());
    game.mode
        .sim_mut()
        .spawn_enemy(0, Grade::default())
        .expect("the marker is free");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for _ in 0..WALKING_TICKS {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    let mut renderer = HeldRenderer::default();

    held_frame(&mut game, &mut renderer, 1.0);

    let body = &models.full_body;
    let skin = &body.skins()[0];
    let draw = renderer
        .skinned
        .first()
        .expect("the enemy's body was drawn skinned");
    let joint_of = |node: usize| {
        skin.joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("node {node} is not a joint"))
    };
    let drawn_node = |node: usize| {
        let joint = joint_of(node);
        rows_to_affine(&draw.palette[joint]) * skin.inverse_binds[joint].inverse()
    };
    let mut fingers = 0;
    let mut expected = vec![None; body.nodes().len()];
    for (index, bone) in body.nodes().iter().enumerate() {
        let Some((thumb, depth)) = finger_of(bone.name.as_deref()) else {
            continue;
        };
        let parent = bone.parent.expect("a finger hangs from the hand");
        let from = expected[parent].unwrap_or_else(|| drawn_node(parent));
        let curls = if thumb {
            fist.thumb_curl()
        } else {
            fist.curl()
        };
        let turn = Quat::from_axis_angle(fist.axis(), curls[depth - 1].to_radians());
        let want: Affine3A = from * bone.local * Affine3A::from_quat(turn);
        expected[index] = Some(want);
        let drawn = drawn_node(index);
        assert!(
            drawn.abs_diff_eq(want, 1e-3),
            "finger node {index} ({:?}) is drawn {drawn:?}, not in the fist pose {want:?}",
            bone.name
        );
        fingers += 1;
    }
    assert_eq!(fingers, 30, "fifteen finger joints on each hand");
}

/// How far, as a transform, `draw`'s joint palette turns each finger of `body` from where its
/// drawn parent and its rest-local transform put it: the clip leaves them at rest (identity),
/// the fist bends them.
fn finger_turns(body: &moho_level::Model, draw: &HeldSkinned) -> Vec<((bool, usize), Affine3A)> {
    let skin = &body.skins()[0];
    let drawn_node = |node: usize| {
        let joint = skin
            .joints
            .iter()
            .position(|&joint| joint == node)
            .unwrap_or_else(|| panic!("node {node} is not a joint"));
        rows_to_affine(&draw.palette[joint]) * skin.inverse_binds[joint].inverse()
    };
    body.nodes()
        .iter()
        .enumerate()
        .filter_map(|(index, bone)| {
            let finger = finger_of(bone.name.as_deref())?;
            let parent = bone.parent.expect("a finger hangs from the hand");
            let turn = (drawn_node(parent) * bone.local).inverse() * drawn_node(index);
            Some((finger, turn))
        })
        .collect()
}

fn fist_turn(fist: &Fist, (thumb, depth): (bool, usize)) -> Affine3A {
    let curls = if thumb {
        fist.thumb_curl()
    } else {
        fist.curl()
    };
    Affine3A::from_quat(Quat::from_axis_angle(
        fist.axis(),
        curls[depth - 1].to_radians(),
    ))
}

/// A settled game with the player's body, and the fist when one is given.
fn player_game(fist: Option<&Fist>) -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mode = ArenaMode::without_waves(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    if let Some(fist) = fist {
        game = game.with_fist(fist.clone());
    }
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for _ in 0..90 {
        tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    }
    (game, models)
}

/// The fingers of the first skinned draw of a frame of `game`, as turns from their rest.
fn drawn_turns(
    game: &mut SearchlightGame,
    renderer: &mut HeldRenderer,
    body: &moho_level::Model,
) -> Vec<((bool, usize), Affine3A)> {
    held_frame(game, renderer, 1.0);
    let draw = renderer
        .skinned
        .first()
        .expect("the body was drawn skinned");
    finger_turns(body, draw)
}

#[test]
fn the_player_and_observer_bodies_draw_fists_with_a_fist_and_clip_fingers_without() {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let fist = Fist::load(&roots).expect("the shipped fist loads");
    let (mut fisted, models) = player_game(Some(&fist));
    let (mut bare, _) = player_game(None);

    let (mut fisted_renderer, mut bare_renderer) =
        (HeldRenderer::default(), HeldRenderer::default());

    let first_person = drawn_turns(&mut fisted, &mut fisted_renderer, &models.body);
    let bare_first_person = drawn_turns(&mut bare, &mut bare_renderer, &models.body);
    fisted.observer = true;
    bare.observer = true;
    let observer = drawn_turns(&mut fisted, &mut fisted_renderer, &models.full_body);
    let bare_observer = drawn_turns(&mut bare, &mut bare_renderer, &models.full_body);

    for (name, turns) in [("first person", &first_person), ("observer", &observer)] {
        assert_eq!(turns.len(), 30, "{name}: fifteen joints on each hand");
        for &(finger, turn) in turns {
            assert!(
                turn.abs_diff_eq(fist_turn(&fist, finger), 1e-3),
                "{name}: finger {finger:?} is turned {turn:?}, not into the fist"
            );
        }
    }
    for (name, turns) in [
        ("first person", &bare_first_person),
        ("observer", &bare_observer),
    ] {
        assert_eq!(turns.len(), 30, "{name}");
        for &(finger, turn) in turns {
            assert!(
                turn.abs_diff_eq(Affine3A::IDENTITY, 1e-3),
                "{name}: finger {finger:?} was turned {turn:?} with no fist given"
            );
            assert!(
                !fist_turn(&fist, finger).abs_diff_eq(Affine3A::IDENTITY, 1e-3),
                "the fist bends {finger:?}"
            );
        }
    }
}

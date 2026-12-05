use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::DT;

fn held_model() -> Arc<moho_level::Model> {
    let path = crate::assets_root().join(crate::body::PLAYER_BODY);
    Arc::new(moho_level::load_model(&path).expect("the placeholder player body loads"))
}

fn held_sim() -> (SearchlightSim, Arc<moho_level::Model>) {
    let model = held_model();
    let sim = arena_sim(rifle_with(5), vec![]).with_player_body(Arc::clone(&model));
    (sim, model)
}

fn base_clip(sim: &SearchlightSim, model: &moho_level::Model) -> String {
    let animator = sim.player_animator().expect("the sim has a player body");
    model.clips()[animator.base().clip()]
        .name()
        .expect("the clip is named")
        .to_owned()
}

fn base_time(sim: &SearchlightSim) -> f32 {
    sim.player_animator()
        .expect("the sim has a player body")
        .base()
        .time()
}

fn walk_forward() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

#[test]
fn walking_switches_the_base_to_rifle_walk_and_stopping_back_to_idle() {
    let (mut sim, model) = held_sim();

    sim.tick(&idle(), DT);

    let animator = sim.player_animator().expect("the sim has a player body");
    assert_eq!(base_clip(&sim, &model), "rifle_idle");
    assert_eq!(animator.base().playback(), moho_level::anim::Playback::Loop);

    let mut switched = false;
    for _ in 0..60 {
        sim.tick(&walk_forward(), DT);
        if base_clip(&sim, &model) == "rifle_walk" {
            switched = true;
            break;
        }
    }
    assert!(switched, "the base never switched to rifle_walk");
    hold(&mut sim, &walk_forward(), 30);
    assert_eq!(base_clip(&sim, &model), "rifle_walk");
    assert!(
        base_time(&sim) > 0.3,
        "the walk keeps playing and is not restarted every tick: {}",
        base_time(&sim)
    );

    hold(&mut sim, &idle(), 180);

    assert_eq!(base_clip(&sim, &model), "rifle_idle");
    let animator = sim.player_animator().expect("the sim has a player body");
    assert_eq!(animator.base().playback(), moho_level::anim::Playback::Loop);
}

#[test]
fn a_clip_switched_on_a_tick_shows_its_first_pose_that_tick() {
    let (mut sim, model) = held_sim();
    sim.tick(&idle(), DT);

    let mut switch_time = None;
    for _ in 0..60 {
        sim.tick(&walk_forward(), DT);
        if base_clip(&sim, &model) == "rifle_walk" {
            switch_time = Some(base_time(&sim));
            break;
        }
    }

    assert_eq!(switch_time, Some(0.0));
}

#[test]
fn a_dead_player_keeps_the_last_pose() {
    let (mut sim, _) = held_sim();
    hold(&mut sim, &walk_forward(), 20);
    let last = sim.player_pose().expect("a living player has a pose");
    sim.kill_player();
    assert!(sim.player_body().is_dead());

    for _ in 0..30 {
        sim.tick(&walk_forward(), DT);

        assert_eq!(sim.player_pose().as_ref(), Some(&last));
    }
}

#[test]
fn looking_up_and_down_sets_the_aim_pitch_within_the_limit() {
    let limit = 45.0_f32.to_radians();
    let (mut sim, _) = held_sim();
    let looks = [
        (0.3, 0.3, 0.3),
        (0.3, 0.6, 0.6),
        (0.6, 1.2, limit),
        (-2.4, -1.2, -limit),
        (0.9, -0.3, -0.3),
    ];

    for (delta, view, body) in looks {
        sim.tick(&turning(0.0, delta), DT);

        let pitch = sim.player().pitch;
        let aim = sim
            .player_animator()
            .expect("the sim has a player body")
            .aim_pitch();
        assert!(
            (pitch - view).abs() < 1e-4,
            "the view is at {pitch}, not {view}"
        );
        assert!(
            (aim - body).abs() < 1e-4,
            "the view at {view} aims the body at {aim}, not {body}"
        );
    }
}

#[test]
fn two_runs_of_the_same_inputs_give_equal_player_poses_every_tick() {
    let (mut first, _) = held_sim();
    let (mut second, _) = held_sim();
    let script: Vec<SearchlightCommand> = (0..240)
        .map(|tick| match tick / 60 {
            0 => walk_forward(),
            1 => SearchlightCommand {
                lean: Some(LeanSide::Left),
                ..turning(0.01, 0.01)
            },
            2 => SearchlightCommand {
                lean: Some(LeanSide::Right),
                ..walking(None)
            },
            _ => turning(-0.005, -0.012),
        })
        .collect();
    let mut poses = Vec::new();

    for command in &script {
        first.tick(command, DT);
        second.tick(command, DT);

        let a = first.player_pose().expect("the first sim has a body");
        let b = second.player_pose().expect("the second sim has a body");
        assert_eq!(a, b);
        poses.push(a);
    }

    assert!(
        poses.windows(2).any(|pair| pair[0] != pair[1]),
        "the pose never changed over the run"
    );
    assert_ne!(
        poses[0], poses[239],
        "walking, leaning and looking moves the body"
    );
}

#[test]
fn a_sim_without_a_player_body_has_no_pose() {
    let mut sim = arena_sim(rifle_with(5), vec![]);

    sim.tick(&idle(), DT);
    hold(&mut sim, &walk_forward(), 10);

    assert!(sim.player_pose().is_none());
    assert!(sim.player_animator().is_none());
}

#[test]
fn a_restarted_sim_poses_the_player_like_a_fresh_one() {
    let (mut restarted, _) = held_sim();
    let (mut fresh, _) = held_sim();
    hold(&mut restarted, &walk_forward(), 40);
    hold(&mut restarted, &turning(0.3, 0.4), 5);
    restarted.kill_player();
    let restart = SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    };
    restarted.tick(&restart, DT);
    assert!(!restarted.player_body().is_dead());
    assert_eq!(restarted.player_pose(), fresh.player_pose());
    let script: Vec<SearchlightCommand> = (0..90)
        .map(|tick| match tick / 30 {
            0 => walk_forward(),
            1 => turning(0.01, 0.02),
            _ => idle(),
        })
        .collect();

    for (tick, command) in script.iter().enumerate() {
        restarted.tick(command, DT);
        fresh.tick(command, DT);

        assert_eq!(
            restarted.player_pose(),
            fresh.player_pose(),
            "tick {tick} after the restart"
        );
    }
    assert_eq!(restarted.player_animator(), fresh.player_animator());
}

use std::f32::consts::FRAC_PI_2;

use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, arena_with, flat_floor, long_floor};

/// The player at the origin behind a 1.4 m crate across z from 2 to 3 m, and an enemy 8 m
/// ahead of the player facing the crate, not yet spawned.
fn crate_scene() -> SearchlightSim {
    let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
    scene_aiming_at(&[crate_box], BodyPart::Torso)
}

/// [`crate_scene`] with `boxes` for cover and the enemy aiming at `aim_at`.
fn scene_aiming_at(boxes: &[(Vec3, Vec3)], aim_at: BodyPart) -> SearchlightSim {
    let enemy = Vec3::new(0.0, 0.0, 8.0);
    let toward_crate = enemy + Vec3::new(0.0, 0.0, -0.3);
    let arena = arena_with(boxes, Vec3::ZERO, &[enemy], &[toward_crate]);
    let mut config = crouching_config();
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    SearchlightSim::with_start(arena, config, Start::Empty)
}

/// Crouches `sim`'s player, lets it settle and spawns the enemy.
fn crouch_then_spawn_the_enemy(sim: &mut SearchlightSim) {
    hold(sim, &idle(), SETTLE_TICKS);
    sim.tick(&crouch_press(), DT);
    hold(sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "pressing crouch never crouched the player"
    );
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
}

#[test]
fn a_crouched_player_behind_a_1_4_m_crate_is_unseen() {
    let mut behind = crate_scene();
    let mut in_the_open = scene_aiming_at(&[], BodyPart::Torso);
    crouch_then_spawn_the_enemy(&mut behind);
    crouch_then_spawn_the_enemy(&mut in_the_open);

    let hidden = run_leaning(&mut behind, None, 90);
    let exposed = run_leaning(&mut in_the_open, None, 90);

    assert_eq!(enemy_fired_count(&hidden), 0, "{hidden:?}");
    assert!(parts_hit(&hidden).is_empty(), "{hidden:?}");
    assert!(
        enemy_fired_count(&exposed) >= 1,
        "with no crate the enemy never saw the crouched player: {exposed:?}"
    );
}

#[test]
fn an_enemy_aims_at_a_crouched_players_posed_part_in_the_open() {
    for aim_at in [BodyPart::Head, BodyPart::Torso] {
        let mut sim = scene_aiming_at(&[], aim_at);
        crouch_then_spawn_the_enemy(&mut sim);

        let feedback = run_leaning(&mut sim, None, 90);

        let parts = parts_hit(&feedback);
        assert!(!parts.is_empty(), "{aim_at:?}: no shot hit: {feedback:?}");
        assert!(
            parts.iter().all(|&part| part == aim_at),
            "{aim_at:?}: the shots struck {parts:?}"
        );
    }
}

/// Lays `sim`'s player down, lets it settle and spawns the enemy.
fn lie_down_then_spawn_the_enemy(sim: &mut SearchlightSim) {
    lie_down(sim);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
}

/// Lays `sim`'s player down and lets it settle.
fn lie_down(sim: &mut SearchlightSim) {
    hold(sim, &idle(), SETTLE_TICKS);
    sim.tick(&prone_press(), DT);
    hold(sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Prone,
        "pressing prone never laid the player down"
    );
}

#[test]
fn a_prone_player_behind_a_1_4_m_crate_is_unseen() {
    let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
    let mut behind = prone_scene_aiming_at(&[crate_box], BodyPart::Torso);
    let mut in_the_open = prone_scene_aiming_at(&[], BodyPart::Torso);
    lie_down_then_spawn_the_enemy(&mut behind);
    lie_down_then_spawn_the_enemy(&mut in_the_open);

    let hidden = run_leaning(&mut behind, None, 90);
    let exposed = run_leaning(&mut in_the_open, None, 90);

    assert_eq!(enemy_fired_count(&hidden), 0, "{hidden:?}");
    assert!(parts_hit(&hidden).is_empty(), "{hidden:?}");
    assert!(
        enemy_fired_count(&exposed) >= 1,
        "with no crate the enemy never saw the prone player: {exposed:?}"
    );
}

#[test]
fn an_enemy_hits_a_prone_player_in_the_open() {
    let mut facing = prone_scene_aiming_at(&[], BodyPart::Torso);
    lie_down_then_spawn_the_enemy(&mut facing);

    let feedback = run_leaning(&mut facing, None, 90);

    assert!(
        !parts_hit(&feedback).is_empty(),
        "no shot hit the prone player facing the enemy: {feedback:?}"
    );
    // Side-on, no part shields another from the enemy.
    for aim_at in [BodyPart::Head, BodyPart::Torso] {
        let mut sim = prone_scene_aiming_at(&[], aim_at);
        // The prone turn takes many ticks, so the enemy appears once the player faces side-on.
        lie_down(&mut sim);
        let mut sim = turned(sim, FRAC_PI_2);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_leaning(&mut sim, None, 90);

        let parts = parts_hit(&feedback);
        assert!(!parts.is_empty(), "{aim_at:?}: no shot hit: {feedback:?}");
        assert!(
            parts.iter().all(|&part| part == aim_at),
            "{aim_at:?}: the shots struck {parts:?}"
        );
    }
}

#[test]
fn a_standing_player_behind_a_1_4_m_crate_is_seen() {
    let mut sim = crate_scene();
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");

    let feedback = run_leaning(&mut sim, None, 90);

    assert!(
        enemy_fired_count(&feedback) >= 1,
        "the enemy never saw the standing player: {feedback:?}"
    );
}

#[test]
fn a_ray_at_a_crouched_part_hits_it() {
    let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
    let parts = [
        BodyPart::Head,
        BodyPart::Torso,
        BodyPart::LeftLeg,
        BodyPart::RightLeg,
    ];
    for yaw in [0.0, FRAC_PI_2] {
        let sim = turned(crouched_on(flat_floor()), yaw);

        for part in parts {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");

            let struck = struck_from_the_feet(&sim, crouched[slot].offset);

            assert_eq!(
                struck,
                Some(SurfaceTag::Player(part)),
                "yaw {yaw}: a ray at the crouched {part:?}"
            );
        }
    }
}

#[test]
fn a_ray_at_the_standing_head_misses_a_crouched_player() {
    let crouched = crouched_on(flat_floor());
    let standing = settled_on(flat_floor());
    let head = Vec3::new(0.0, 1.635, 0.0);

    let over_the_crouched = struck_from_the_feet(&crouched, head);
    let over_the_standing = struck_from_the_feet(&standing, head);

    assert_eq!(
        over_the_standing,
        Some(SurfaceTag::Player(BodyPart::Head)),
        "a standing player's head is there"
    );
    assert_eq!(over_the_crouched, None);
    for height in [1.3, 1.5] {
        let struck = struck_from_the_feet(&crouched, Vec3::new(0.0, height, 0.0));

        assert_eq!(struck, None, "a ray {height} m above the feet");
    }
}

/// What a ray from 3 m behind `above_feet`, along the facing, strikes first.
fn struck_from_behind(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    let feet = Vec3::new(state.position.x, 0.0, state.position.z);
    let forward = facing * Vec3::Z;
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: feet + facing * above_feet - forward * 3.0,
            direction: forward,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

#[test]
fn a_ray_down_between_the_lying_legs_meets_no_torso() {
    let sim = prone_on(flat_floor());

    let struck = struck_from_above(&sim, Vec3::new(0.0, 0.0, -0.2));

    assert!(
        !matches!(struck, Some(SurfaceTag::Player(_))),
        "the gap between the lying legs: {struck:?}"
    );
}

#[test]
fn a_ray_at_a_lying_part_hits_it() {
    let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let parts = [
        BodyPart::Head,
        BodyPart::Torso,
        BodyPart::LeftLeg,
        BodyPart::RightLeg,
    ];
    for yaw in [0.0, FRAC_PI_2] {
        let sim = turned(prone_on(flat_floor()), yaw);

        for part in parts {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");

            let struck = struck_from_above(&sim, lying[slot].offset);

            assert_eq!(
                struck,
                Some(SurfaceTag::Player(part)),
                "yaw {yaw}: a ray down at the lying {part:?}"
            );
        }
    }
}

#[test]
fn a_ray_along_the_length_meets_the_head_ahead_and_a_leg_behind() {
    let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let slot = |part| {
        BodyPart::ALL
            .iter()
            .position(|&p| p == part)
            .expect("BodyPart::ALL lists every part")
    };
    for yaw in [0.0, FRAC_PI_2] {
        let sim = turned(prone_on(flat_floor()), yaw);

        let from_ahead = struck_from_the_feet(&sim, lying[slot(BodyPart::Head)].offset);
        let from_behind = struck_from_behind(&sim, lying[slot(BodyPart::LeftLeg)].offset);

        assert_eq!(
            from_ahead,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "yaw {yaw}: the head lies ahead of the rest"
        );
        assert_eq!(
            from_behind,
            Some(SurfaceTag::Player(BodyPart::LeftLeg)),
            "yaw {yaw}: the legs trail behind the rest"
        );
    }
}

#[test]
fn a_ray_over_a_prone_player_misses_where_the_taller_bodies_were() {
    let lying = prone_on(flat_floor());

    for height in [0.8, 1.025, 1.3, 1.635] {
        let struck = struck_from_the_feet(&lying, Vec3::new(0.0, height, 0.0));

        assert_eq!(struck, None, "a ray {height} m above the feet");
    }
}

#[test]
fn the_dummy_hit_volumes_are_the_standing_pose() {
    let standing = searchlight_rules::pose(searchlight_rules::Stance::Standing);

    let dummy = dummy_hit_volumes(0);

    for (i, (volume, posed)) in dummy.iter().zip(&standing).enumerate() {
        let from_the_feet = volume.offset + Vec3::Y * STAND_HEIGHT;
        assert_eq!(part_of(volume), BodyPart::ALL[i]);
        assert!(
            from_the_feet.abs_diff_eq(posed.offset, 1e-4),
            "{:?}: {from_the_feet:?} vs {:?}",
            BodyPart::ALL[i],
            posed.offset
        );
        assert!(
            volume.half_extents.abs_diff_eq(posed.half_extents, 1e-4),
            "{:?}: {:?} vs {:?}",
            BodyPart::ALL[i],
            volume.half_extents,
            posed.half_extents
        );
        assert!(
            volume.rotation.abs_diff_eq(posed.rotation, 1e-5),
            "{:?}",
            BodyPart::ALL[i]
        );
    }
}

#[test]
fn level_shots_across_a_crouched_players_hips_all_hit_a_part() {
    const MARGIN: f32 = 0.05;
    let sim = crouched_on(flat_floor());
    let volumes: [HitVolume; 6] = sim
        .player_hit_volumes()
        .try_into()
        .expect("the six posed volumes");
    // The join of torso and legs: the open hip band, if the pose leaves one, and 5 cm
    // either side, so the span is never empty.
    let (open_low, open_high) = hip_band(&volumes);
    let (low, high) = (open_low - MARGIN, open_high + MARGIN);
    let reach = |part| {
        let volume = volume_of(&volumes, part);
        let axes = glam::Mat3::from_quat(volume.rotation);
        let half = volume.half_extents;
        axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z
    };
    let across = |part| {
        let centre = volume_of(&volumes, part).offset.x;
        (centre - reach(part).x, centre + reach(part).x)
    };
    let (torso_left, torso_right) = across(BodyPart::Torso);
    let leg_spans = [across(BodyPart::LeftLeg), across(BodyPart::RightLeg)];
    let mut misses = Vec::new();
    let mut shots = 0;

    let mut x = torso_left + 0.005;
    while x < torso_right - 0.005 {
        // Columns over a leg: the gap between the legs is open below the join in any pose.
        if leg_spans.iter().any(|&(from, to)| from <= x && x <= to) {
            let mut y = low + 0.005;
            while y < high - 0.005 {
                shots += 1;
                let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                if !matches!(struck, Some(SurfaceTag::Player(_))) {
                    misses.push((x, y, struck));
                }
                y += 0.01;
            }
        }
        x += 0.01;
    }

    assert!(shots >= 40, "only {shots} shots were fired");
    assert!(
        misses.is_empty(),
        "{} shots passed through the crouched hips, first {:?}",
        misses.len(),
        misses.first()
    );
}

fn rules_stance(stance: moho_physics::Stance) -> searchlight_rules::Stance {
    match stance {
        moho_physics::Stance::Stand => searchlight_rules::Stance::Standing,
        moho_physics::Stance::Crouch => searchlight_rules::Stance::Crouched,
        moho_physics::Stance::Prone => searchlight_rules::Stance::Prone,
    }
}

#[test]
fn a_ray_at_the_head_of_the_blended_pose_hits_it_on_every_tick_of_a_leg() {
    type Beginning = Option<fn() -> SearchlightSim>;

    /// A prone-tuned player at rest crouched.
    fn crouched_for_prone() -> SearchlightSim {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim
    }

    let mut sim = settled_on(flat_floor());
    // (a player to start the row from, or `None` to go on with the last row's, the press, the
    // stance the leg goes to, the ticks of the leg)
    let rows: [(Beginning, _, _, _); 4] = [
        (
            None,
            crouch_press(),
            moho_physics::Stance::Crouch,
            CROUCH_TICKS,
        ),
        (
            None,
            crouch_press(),
            moho_physics::Stance::Stand,
            CROUCH_TICKS,
        ),
        (
            Some(crouched_for_prone),
            prone_press(),
            moho_physics::Stance::Prone,
            PRONE_TICKS,
        ),
        (
            None,
            crouch_press(),
            moho_physics::Stance::Crouch,
            PRONE_TICKS,
        ),
    ];

    for (start, press, legs_to, leg_ticks) in rows {
        if let Some(start) = start {
            sim = start();
        }
        sim.tick(&press, DT);
        for tick in 1..=leg_ticks {
            let state = sim.player();
            assert_eq!(
                state.stance, legs_to,
                "tick {tick}: the leg never started toward {legs_to:?}"
            );
            let fraction = f32::from(state.progress) / leg_ticks as f32;
            let head = searchlight_rules::blended_pose(
                rules_stance(state.from),
                rules_stance(state.stance),
                fraction,
            )[0]
            .offset;

            let struck = struck_from_the_feet(&sim, head);

            assert_eq!(
                struck,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "tick {tick} of the leg to {legs_to:?}: a ray at the head posed {fraction} of the way"
            );
            sim.tick(&idle(), DT);
        }
    }
}

/// A command that holds sprint and forward, with a crouch press when `crouch`.
fn sprinting(crouch: bool) -> SearchlightCommand {
    SearchlightCommand {
        crouch,
        ..moving(1.0, 0.0, None, true)
    }
}

#[test]
fn crouching_while_holding_sprint_stays_crouched_until_sprint_is_pressed_again() {
    let mut sim = settled_on(long_floor());
    hold(&mut sim, &sprinting(false), 20);
    let sprint_speed = ground_speed(&sim);

    sim.tick(&sprinting(true), DT);
    hold(&mut sim, &sprinting(false), 60);
    let held_stance = sim.player().stance;
    let held_speed = ground_speed(&sim);
    hold(&mut sim, &moving(1.0, 0.0, None, false), 2);
    hold(&mut sim, &sprinting(false), 60);

    assert!(
        (sprint_speed - 7.0).abs() < 0.5,
        "the player was sprinting before crouching, got {sprint_speed}"
    );
    assert_eq!(
        held_stance,
        moho_physics::Stance::Crouch,
        "a sprint key held through the crouch stood the player up"
    );
    assert!(
        (held_speed - 2.0).abs() < 0.1,
        "crouched with sprint held walks at half pace, got {held_speed}"
    );
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Stand,
        "pressing sprint again did not stand the player up"
    );
    assert!(
        (ground_speed(&sim) - 7.0).abs() < 0.1,
        "standing, the player sprints, got {}",
        ground_speed(&sim)
    );
}

fn jump_held() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

#[test]
fn a_jump_held_through_the_stand_up_does_not_jump_when_the_player_stands() {
    let mut sim = crouched_on(flat_floor());
    let mut airborne = Vec::new();

    for tick in 1..=40 {
        sim.tick(&jump_held(), DT);
        let state = sim.player();
        if !state.grounded || state.velocity.y.abs() > 0.5 {
            airborne.push((tick, state.velocity.y));
        }
    }
    let standing = sim.is_standing();
    hold(&mut sim, &idle(), 2);
    sim.tick(&jump_held(), DT);
    let rise = sim.player().velocity.y;

    assert!(
        airborne.is_empty(),
        "the player left the ground: {airborne:?}"
    );
    assert!(standing, "the player never stood");
    assert!(rise > 1.0, "a fresh jump press did not jump, got {rise}");
}

#[test]
fn a_crouch_pressed_with_jump_still_held_after_standing_up_crouches() {
    let mut sim = crouched_on(flat_floor());
    hold(&mut sim, &jump_held(), 40);
    assert!(sim.is_standing(), "the held jump never stood the player up");

    sim.tick(
        &SearchlightCommand {
            crouch: true,
            ..jump_held()
        },
        DT,
    );
    hold(&mut sim, &jump_held(), 40);

    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
}

#[test]
fn a_crouch_pressed_while_holding_jump_on_flat_ground_crouches() {
    let mut sim = settled_on(flat_floor());
    hold(&mut sim, &jump_held(), 120);
    assert!(sim.player().grounded, "the player is still in the air");

    sim.tick(
        &SearchlightCommand {
            crouch: true,
            ..jump_held()
        },
        DT,
    );
    hold(&mut sim, &jump_held(), 40);

    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
}

#[test]
fn a_jump_held_across_a_restart_does_not_stand_a_crouch_pressed_after_it() {
    let mut sim = crouched_on(flat_floor());
    sim.kill_player();
    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..jump_held()
        },
        DT,
    );
    hold(&mut sim, &jump_held(), 120);

    sim.tick(
        &SearchlightCommand {
            crouch: true,
            ..jump_held()
        },
        DT,
    );
    hold(&mut sim, &jump_held(), 40);

    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
}
#[test]
fn restarting_while_crouched_stands_the_player_with_no_stale_sprint_press() {
    let mut sim = crouched_on(flat_floor());
    sim.kill_player();
    let restart_holding_shift = SearchlightCommand {
        restart: true,
        sprint: true,
        ..SearchlightCommand::default()
    };

    sim.tick(&restart_holding_shift, DT);

    assert!(sim.is_standing(), "the restarted player is not standing");
    assert_eq!(
        struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the restarted player's head is not at standing height"
    );
    let crouch_holding_shift = SearchlightCommand {
        crouch: true,
        sprint: true,
        ..SearchlightCommand::default()
    };
    sim.tick(&crouch_holding_shift, DT);
    hold(
        &mut sim,
        &SearchlightCommand {
            sprint: true,
            ..SearchlightCommand::default()
        },
        40,
    );
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "a Shift held across the restart counted as a press"
    );
}

#[test]
fn sprint_pressed_under_the_overhang_is_refused_and_not_retried() {
    let mut sim = refused_under_the_overhang();
    let mut speeds = Vec::new();

    for _ in 0..30 {
        sim.tick(&moving(1.0, 0.0, None, true), DT);
        speeds.push(ground_speed(&sim));
    }
    let stamina = sim.stamina();
    let stance = sim.player().stance;
    walk_to(&mut sim, 5.8);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert_eq!(stance, moho_physics::Stance::Crouch);
    assert!(
        speeds.last().is_some_and(|speed| (speed - 2.0).abs() < 0.1),
        "the player walks at crouch speed, got {speeds:?}"
    );
    assert!(
        speeds.iter().all(|&speed| speed < 2.1),
        "the player sped past crouch speed: {speeds:?}"
    );
    assert_eq!(stamina, 5.0, "the refused stand-up drained stamina");
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "once clear the player stood up by itself"
    );
}

#[test]
fn sprint_pressed_mid_leg_turns_the_rise_back_and_sprints_only_once_standing() {
    let mut sim = settled_on(long_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), 8);
    let lowest = sim.player_eye().y;
    let sprint = moving(1.0, 0.0, None, true);
    let mut ticks = Vec::new();

    for _ in 0..40 {
        sim.tick(&sprint, DT);
        ticks.push((
            sim.is_standing(),
            ground_speed(&sim),
            sim.stamina(),
            sim.player_eye().y,
        ));
    }

    assert!(
        ticks[0].3 > lowest,
        "the eye did not turn back up: {lowest} then {}",
        ticks[0].3
    );
    assert!(
        ticks.windows(2).all(|pair| pair[1].3 >= pair[0].3),
        "the eye dipped on the way up: {ticks:?}"
    );
    for (tick, (standing, speed, stamina, _)) in ticks.iter().enumerate() {
        if !standing {
            assert!(
                *speed < 4.1 && *stamina == 5.0,
                "tick {}: sprinting before standing, speed {speed}, stamina {stamina}",
                tick + 1
            );
        }
    }
    assert!(ticks.iter().any(|t| !t.0), "the player was never rising");
    let last = ticks.last().expect("forty ticks");
    assert!(last.0, "the player never stood");
    assert!((last.1 - 7.0).abs() < 0.1, "sprint speed, got {}", last.1);
}

#[test]
fn crouching_while_sprinting_ends_the_sprint_on_the_press_tick_and_stamina_recovers() {
    let mut sim = settled_on(long_floor());
    hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
    let sprint_speed = ground_speed(&sim);
    let drained = sim.stamina();
    let mut speeds = Vec::new();

    sim.tick(&sprinting(true), DT);
    let after_press = sim.stamina();
    speeds.push(ground_speed(&sim));
    for _ in 0..90 {
        sim.tick(&sprinting(false), DT);
        speeds.push(ground_speed(&sim));
    }

    assert!(
        (sprint_speed - 7.0).abs() < 0.5,
        "sprinting, got {sprint_speed}"
    );
    assert!(
        after_press > drained,
        "the press tick still drained stamina: {drained} then {after_press}"
    );
    assert!(
        speeds.windows(2).all(|pair| pair[1] <= pair[0] + 1e-3),
        "the player sped up after crouching: {speeds:?}"
    );
    assert!(speeds[0] < sprint_speed, "no slowing on the press tick");
    assert!(
        (speeds[90] - 2.0).abs() < 0.1,
        "crouched with sprint held walks at half pace, got {}",
        speeds[90]
    );
    assert!(
        sim.stamina() > drained + 0.5,
        "stamina did not recover while crouched: {drained} then {}",
        sim.stamina()
    );
}

/// What a ray from 3 m ahead of the player, straight at `from_eye` measured from the eye the
/// engine reports (the player may be in the air), strikes first.
fn struck_from_the_eye(sim: &SearchlightSim, from_eye: Vec3) -> Option<SurfaceTag> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    let forward = facing * Vec3::Z;
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: sim.player_eye() + facing * from_eye + forward * 3.0,
            direction: -forward,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

#[test]
fn crouching_in_the_air_keeps_the_volumes_on_the_eye_and_lands_crouched() {
    let mut sim = settled_on(flat_floor());
    sim.tick(&jump_held(), DT);
    hold(&mut sim, &idle(), 5);
    assert!(!sim.player().grounded, "the player never left the ground");
    let mut heads = Vec::new();
    let mut landed = false;

    sim.tick(&crouch_press(), DT);
    for tick in 1..=120 {
        let state = sim.player();
        landed |= state.grounded;
        let fraction = if state.from == state.stance {
            1.0
        } else {
            f32::from(state.progress) / CROUCH_TICKS as f32
        };
        // The head's height above the eye, blended by the leg like the eye is: from the
        // standing head 0.005 m above the standing eye to the crouched head 0.025 m below
        // the crouched eye.
        let head_above_eye = |stance: moho_physics::Stance, eye: f32| {
            searchlight_rules::pose(rules_stance(stance))[0].offset.y - eye
        };
        let eye_of = |stance| match stance {
            moho_physics::Stance::Stand => STANDING_EYE,
            _ => CROUCHED_EYE,
        };
        let from = head_above_eye(state.from, eye_of(state.from));
        let to = head_above_eye(state.stance, eye_of(state.stance));
        let head = Vec3::Y * (from + (to - from) * fraction);
        heads.push((tick, state.grounded, struck_from_the_eye(&sim, head)));
        sim.tick(&idle(), DT);
    }

    assert!(
        heads
            .iter()
            .all(|(_, _, struck)| *struck == Some(SurfaceTag::Player(BodyPart::Head))),
        "a ray at the blended head missed on: {:?}",
        heads
            .iter()
            .filter(|(_, _, s)| *s != Some(SurfaceTag::Player(BodyPart::Head)))
            .collect::<Vec<_>>()
    );
    assert!(landed, "the player never landed");
    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    assert!(sim.player().grounded);
    // The engine rests a landed capsule about 1.2 cm above the floor.
    assert!(
        (sim.player_eye().y - CROUCHED_EYE).abs() < 0.02,
        "the eye rests at crouched height, got {}",
        sim.player_eye().y
    );
}

/// Where the crouched player's `part` centre sits when fully leaning `side`, in the body
/// frame (right is -X) measured up from the feet: head, torso and arms roll 12 degrees about
/// the hips (0.405 m up, the crouched torso's bottom) and slide so the head centre is 0.35 m
/// toward `side`; the legs stay.
fn crouched_leaned_centre(part: BodyPart, side: LeanSide) -> Vec3 {
    let sign = match side {
        LeanSide::Right => 1.0,
        LeanSide::Left => -1.0,
    };
    let slot = BodyPart::ALL
        .iter()
        .position(|&p| p == part)
        .expect("BodyPart::ALL lists every part");
    let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
    let hip = Vec3::new(0.0, 0.405, 0.0);
    let roll = Quat::from_rotation_z(sign * 12.0_f32.to_radians());
    let rolled = |point: Vec3| hip + roll * (point - hip);
    if matches!(part, BodyPart::LeftLeg | BodyPart::RightLeg) {
        return crouched[slot].offset;
    }
    let slide = -sign * 0.35 - rolled(crouched[0].offset).x;
    rolled(crouched[slot].offset) + Vec3::new(slide, 0.0, 0.0)
}

#[test]
fn a_crouched_player_leaning_is_struck_at_the_leaned_head_and_arm_and_not_where_they_were() {
    let arm_of = |side: LeanSide| match side {
        LeanSide::Left => BodyPart::LeftArm,
        LeanSide::Right => BodyPart::RightArm,
    };
    let crouched = searchlight_rules::pose(searchlight_rules::Stance::Crouched);
    let head_slot = 0;
    let arm_slot = |part: BodyPart| {
        BodyPart::ALL
            .iter()
            .position(|&p| p == part)
            .expect("BodyPart::ALL lists every part")
    };
    for yaw in [0.0, FRAC_PI_2] {
        for side in [LeanSide::Left, LeanSide::Right] {
            let mut sim = turned(crouched_on(flat_floor()), yaw);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            assert!(
                (sim.player_lean().amount().abs() - 1.0).abs() < 1e-4,
                "the lean never settled"
            );
            let arm = arm_of(side);

            let at_leaned_head =
                struck_from_the_feet(&sim, crouched_leaned_centre(BodyPart::Head, side));
            let at_unleaned_head = struck_from_the_feet(&sim, crouched[head_slot].offset);
            let at_leaned_arm = struck_from_the_feet(&sim, crouched_leaned_centre(arm, side));
            let at_unleaned_arm = struck_from_the_feet(&sim, crouched[arm_slot(arm)].offset);

            let who = format!("crouched, leaning {side:?} at yaw {yaw}");
            assert_eq!(
                at_leaned_head,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "{who}: a ray at the leaned head"
            );
            assert_ne!(
                at_unleaned_head,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "{who}: the head was still where the body is not leaned"
            );
            assert_eq!(
                at_leaned_arm,
                Some(SurfaceTag::Player(arm)),
                "{who}: a ray at the leaned arm"
            );
            assert_ne!(
                at_unleaned_arm,
                Some(SurfaceTag::Player(arm)),
                "{who}: the arm was still where the body is not leaned"
            );
        }
    }
}

#[test]
fn a_crouch_press_on_the_tick_the_lean_is_released_does_both() {
    let mut sim = settled_on(flat_floor());
    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
    assert!((sim.player_lean().amount() + 1.0).abs() < 1e-4);
    let both = SearchlightCommand {
        crouch: true,
        lean: None,
        ..SearchlightCommand::default()
    };

    sim.tick(&both, DT);
    let lean_after_one = sim.player_lean().amount().abs();
    let stance_after_one = sim.player().stance;
    let eye_after_one = sim.player_eye().y;
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert_eq!(
        stance_after_one,
        moho_physics::Stance::Crouch,
        "the crouch press was lost"
    );
    assert!(
        eye_after_one < STANDING_EYE - 1e-3,
        "the eye did not start down on the press tick, got {eye_after_one}"
    );
    assert!(
        lean_after_one < 1.0 - 1e-3,
        "the lean release was lost, still {lean_after_one}"
    );
    assert_eq!(sim.player_lean().amount(), 0.0, "the lean never came back");
    assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    assert!((sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE);
    assert_eq!(
        struck_from_the_feet(&sim, Vec3::new(0.0, 1.025, 0.0)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the head is not over the crouched body"
    );
}

#[test]
fn crouch_presses_while_dead_are_ignored_and_the_restarted_player_stands() {
    let mut sim = settled_on(flat_floor());
    sim.kill_player();

    for _ in 0..3 {
        sim.tick(&crouch_press(), DT);
        sim.tick(&idle(), DT);
    }
    let dead_stance = sim.player().stance;
    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );
    hold(&mut sim, &idle(), 40);

    assert_eq!(
        dead_stance,
        moho_physics::Stance::Stand,
        "a crouch press while dead changed the stance"
    );
    assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    assert!(sim.is_standing(), "the restarted player is not standing");
    assert!((sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE);
    assert_eq!(
        struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the restarted player's head is not at standing height"
    );
}

#[test]
fn a_lying_hull_is_centred_at_its_radius_and_an_upright_one_at_half_its_length() {
    let mut config = crouching_config();
    let lying = moho_physics::Stature {
        hull: moho_physics::Hull {
            shape: moho_physics::HullShape::Capsule,
            radius: 0.3,
            length: 1.6,
        },
        eye_height: 0.3,
    };
    config.character_body.prone = Some(lying);
    let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let crouched = sim
        .body
        .crouched
        .expect("the shipped body crouches")
        .hull
        .length;

    assert_eq!(sim.hull_centre_height(moho_physics::Stance::Prone), 0.3);
    assert_eq!(
        sim.hull_centre_height(moho_physics::Stance::Crouch),
        crouched / 2.0
    );
    assert_eq!(
        sim.hull_centre_height(moho_physics::Stance::Stand),
        sim.body.standing.hull.length / 2.0
    );
}

#[test]
fn crouching_in_the_air_keeps_the_head_volume_at_the_eye_on_every_tick_of_the_leg() {
    let mut sim = settled_on(flat_floor());
    sim.tick(&jump_held(), DT);
    hold(&mut sim, &idle(), 5);
    assert!(!sim.player().grounded, "the player never left the ground");
    let mut checked = 0;
    let mut misses = Vec::new();

    sim.tick(&crouch_press(), DT);
    for tick in 1..=CROUCH_TICKS {
        let state = sim.player();
        if state.grounded || state.from == state.stance {
            break;
        }
        checked += 1;
        let eye = sim.player_eye();
        let head = sim.leaned_centre(BodyPart::Head);
        let facing = Quat::from_rotation_y(state.yaw);
        let forward = facing * Vec3::Z;
        let struck = resolve_shot(
            &sim.world,
            ShotRay {
                origin: eye + forward * 3.0,
                direction: -forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag);
        if (head.y - eye.y).abs() > 0.15 || struck != Some(SurfaceTag::Player(BodyPart::Head)) {
            misses.push((tick, head.y - eye.y, struck));
        }
        sim.tick(&idle(), DT);
    }

    assert!(checked >= 5, "too few airborne ticks of the leg: {checked}");
    assert!(
        misses.is_empty(),
        "the head left the eye on (tick, head minus eye, ray at the eye): {misses:?}"
    );
}

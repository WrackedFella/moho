use std::f32::consts::FRAC_PI_2;

use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, arena_with, flat_floor, world_with};

/// How far the eye of `sim`'s resting player moves, in metres and the world frame, when the
/// player holds a lean toward `side` until it settles (a full lean unless a wall stops it).
fn eye_shift_of_a_full_lean(sim: &mut SearchlightSim, side: LeanSide) -> Vec3 {
    let at_rest = sim.player_eye();

    hold(sim, &leaning(Some(side)), SETTLE_TICKS);

    sim.player_eye() - at_rest
}

#[test]
fn a_full_lean_shifts_the_eye_in_every_stance() {
    // At yaw 0 the player's right is -X. The shift is the stance's: 0.35 m crouched (the
    // standing reach) and 0.2 m prone.
    let rows = [
        ("crouched", crouched_on(flat_floor()), 0.35),
        ("prone", prone_on(flat_floor()), 0.2),
    ];

    for (stance, mut sim, expected) in rows {
        let moved = eye_shift_of_a_full_lean(&mut sim, LeanSide::Right);

        assert!(
            moved.x < -0.05,
            "{stance}: the eye did not move right: {moved:?}"
        );
        assert!(
            moved.distance(Vec3::new(-expected, 0.0, 0.0)) < 0.01,
            "{stance}: the eye moved {moved:?}, expected {expected} m to the right"
        );
    }
}

#[test]
fn a_prone_lean_reaches_less_far_than_a_crouched_one() {
    let mut crouched = crouched_on(flat_floor());
    let mut prone = prone_on(flat_floor());

    let crouched_reach = eye_shift_of_a_full_lean(&mut crouched, LeanSide::Right).length();
    let prone_reach = eye_shift_of_a_full_lean(&mut prone, LeanSide::Right).length();

    assert!(
        prone_reach > 0.05,
        "the prone eye hardly moved: {prone_reach}"
    );
    assert!(
        prone_reach < crouched_reach - 0.05,
        "prone reached {prone_reach} m, crouched {crouched_reach} m"
    );
}

#[test]
fn a_wall_stops_a_crouched_lean_short() {
    const FACE: f32 = 0.45;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // At yaw 0 the player's right is -X.
    let wall = (
        Vec3::new(-FACE - 1.0, 0.0, -5.0),
        Vec3::new(-FACE, 4.0, 5.0),
    );
    let mut sim = crouched_on(world_with(&[floor, wall]));

    let moved = eye_shift_of_a_full_lean(&mut sim, LeanSide::Right);

    assert!(
        sim.player_eye().x > -FACE,
        "the eye went through the wall at {}: {:?}",
        -FACE,
        sim.player_eye()
    );
    assert!(
        moved.length() <= FACE - 0.15 + 1e-3,
        "the eye is {} m out, within 0.15 m of the wall at {FACE}",
        moved.length()
    );
    assert!(
        (moved.length() - (FACE - 0.15)).abs() < 0.02,
        "the lean should use all the room, the eye moved {}",
        moved.length()
    );
}

/// The 1.4 m crate whose end is at x = -0.44 (it runs off toward +X) across z in [0.6, 0.9],
/// the player at the origin facing +Z and an enemy 8 m ahead and 3 m to the right, aiming at
/// `aim_at`; not yet spawned. Seen from the enemy, a point on the player's line of x -0.35 or
/// further right clears the crate's end and one at x -0.12 or further left is behind it.
fn crate_end_scene(aim_at: BodyPart) -> SearchlightSim {
    let crate_box = (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 1.4, 0.9));
    let enemy = Vec3::new(-3.0, 0.0, 8.0);
    let toward_player = enemy + Vec3::new(0.1, 0.0, -0.28);
    let arena = arena_with(&[crate_box], Vec3::ZERO, &[enemy], &[toward_player]);
    let mut config = crouching_config();
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    SearchlightSim::with_start(arena, config, Start::Empty)
}

/// [`crate_end_scene`] with the player crouched and holding a settled lean toward `side`, and
/// the enemy spawned.
fn crouched_crate_end_duel(side: Option<LeanSide>, aim_at: BodyPart) -> SearchlightSim {
    let mut sim = crate_end_scene(aim_at);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "pressing crouch never crouched the player"
    );
    hold(&mut sim, &leaning(side), SETTLE_TICKS);
    assert_eq!(
        sim.player_lean().side(),
        side,
        "the lean never settled: {:?}",
        sim.player_lean()
    );
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    sim
}

#[test]
fn leaning_past_a_crate_end_crouched_is_seen() {
    let mut behind = crouched_crate_end_duel(None, BodyPart::LeftLeg);
    let mut leaning_out = crouched_crate_end_duel(Some(LeanSide::Right), BodyPart::LeftLeg);

    let hidden = run_leaning(&mut behind, None, 60);
    let seen = run_leaning(&mut leaning_out, Some(LeanSide::Right), 60);

    assert_eq!(
        enemy_fired_count(&hidden),
        0,
        "the crouched player was seen behind the crate: {hidden:?}"
    );
    assert!(
        enemy_fired_count(&seen) >= 1,
        "the enemy never saw the crouched player lean out: {seen:?}"
    );
}

#[test]
fn shots_at_hidden_parts_of_a_crouched_lean_strike_the_crate() {
    // `None`: the shot is fired but strikes the crate, never the player.
    let cases = [
        (BodyPart::Head, Some(BodyPart::Head)),
        (BodyPart::RightArm, Some(BodyPart::RightArm)),
        (BodyPart::LeftLeg, None),
        (BodyPart::RightLeg, None),
        (BodyPart::LeftArm, None),
    ];
    for (aim_at, outcome) in cases {
        let mut sim = crouched_crate_end_duel(Some(LeanSide::Right), aim_at);

        let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 30);

        assert!(
            enemy_fired_count(&feedback) >= 1,
            "{aim_at:?}: the enemy never fired: {feedback:?}"
        );
        let hits = parts_hit(&feedback);
        match outcome {
            Some(part) => {
                assert!(!hits.is_empty(), "{aim_at:?}: no shot landed: {feedback:?}");
                assert!(
                    hits.iter().all(|&struck| struck == part),
                    "{aim_at:?}: struck {hits:?}, expected only {part:?}"
                );
            }
            None => assert!(
                hits.is_empty(),
                "{aim_at:?}: a shot reached the player past the crate: {hits:?}"
            ),
        }
    }
}

/// What a ray along the body's width strikes first, cast at `above_feet` (in the facing frame
/// of a player facing +Z at yaw 0, measured from the feet) from 3 m out on the `from_left`
/// side, or on the right when not.
fn struck_from_the_side(
    sim: &SearchlightSim,
    above_feet: Vec3,
    from_left: bool,
) -> Option<SurfaceTag> {
    let position = sim.player().position;
    let feet = Vec3::new(position.x, 0.0, position.z);
    let outward = if from_left { Vec3::X } else { Vec3::NEG_X };
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: feet + above_feet + outward * 3.0,
            direction: -outward,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

#[test]
fn a_prone_lean_moves_the_head_0_2_m_right_and_leaves_the_legs() {
    let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let mut sim = prone_on(flat_floor());
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    assert!(
        (sim.player_lean().amount() - 1.0).abs() < 1e-4,
        "the lean never settled"
    );
    // At yaw 0 the player's right is -X.
    let leaned_head = prone[0].offset + Vec3::new(-0.2, 0.0, 0.0);

    let at_leaned_head = struck_from_the_feet(&sim, leaned_head);
    let at_rest_head = struck_from_the_feet(&sim, prone[0].offset);
    let at_left_leg = struck_from_the_side(&sim, prone[4].offset, true);
    let at_right_leg = struck_from_the_side(&sim, prone[5].offset, false);

    assert_eq!(
        at_leaned_head,
        Some(SurfaceTag::Player(BodyPart::Head)),
        "a ray at the head 0.2 m to the right"
    );
    assert_ne!(
        at_rest_head,
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the head was still where the body is not leaned"
    );
    assert_eq!(
        at_left_leg,
        Some(SurfaceTag::Player(BodyPart::LeftLeg)),
        "a ray at the left leg's rest position"
    );
    assert_eq!(
        at_right_leg,
        Some(SurfaceTag::Player(BodyPart::RightLeg)),
        "a ray at the right leg's rest position"
    );
}

#[test]
fn a_wall_beside_a_prone_player_stops_the_lean_at_the_room_in_prone_shifts() {
    const FACE: f32 = 0.5;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // At yaw 0 the player's right is -X. The standing body fits, so the wall is met by
    // crawling toward it.
    let wall = (
        Vec3::new(-FACE - 1.0, 0.0, -5.0),
        Vec3::new(-FACE, 4.0, 5.0),
    );
    let mut sim = prone_on(world_with(&[floor, wall]));
    let crawl = SearchlightCommand {
        movement: CharacterCommand {
            right: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    hold(&mut sim, &crawl, 16);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let gap = FACE + sim.player().position.x;
    assert!(
        (0.26..0.34).contains(&gap),
        "the lying player should rest 0.26 to 0.34 m from the wall, at {gap}"
    );
    let at_rest = sim.player_eye();

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let moved = (sim.player_eye() - at_rest).length();
    let room = (gap - 0.15) / 0.2;
    assert!(
        sim.player_eye().x > -FACE,
        "the eye went through the wall: {:?}",
        sim.player_eye()
    );
    assert!(
        (sim.player_lean().amount() - room).abs() < 0.03,
        "the lean should use the room {room} (0.15 m clear of the wall, in 0.2 m shifts), \
             got {}",
        sim.player_lean().amount()
    );
    assert!(
        (moved - (gap - 0.15)).abs() < 0.01,
        "the eye should end 0.15 m short of the wall, it moved {moved} of {gap}"
    );
}

#[test]
fn the_lean_blends_between_crouched_and_prone_shifts_over_the_prone_leg() {
    let mut sim = settled_for_prone_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    // Right is -X at yaw 0.
    let sideways = |sim: &SearchlightSim| sim.player().eye_position().x - sim.player_eye().x;
    assert!(
        (sideways(&sim) - 0.35).abs() < 1e-3,
        "the crouched lean should sit 0.35 m out, at {}",
        sideways(&sim)
    );
    let press = SearchlightCommand {
        prone: true,
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };
    let held = leaning(Some(LeanSide::Right));
    let mut offsets = vec![sideways(&sim)];
    let mut off_the_fraction = Vec::new();

    sim.tick(&press, DT);
    for tick in 0..(PRONE_TICKS + 5) {
        let fraction = sim.leg_fraction();
        let offset = sideways(&sim);
        if (offset - (0.35 - 0.15 * fraction)).abs() > 2e-3 {
            off_the_fraction.push((tick, fraction, offset));
        }
        offsets.push(offset);
        sim.tick(&held, DT);
    }

    let one_tick = 0.15 / PRONE_TICKS as f32;
    for (tick, pair) in offsets.windows(2).enumerate() {
        assert!(
            pair[1] <= pair[0] + 1e-4,
            "tick {tick}: the shift grew from {} to {}",
            pair[0],
            pair[1]
        );
        assert!(
            pair[0] - pair[1] <= one_tick + 5e-4,
            "tick {tick}: the shift jumped from {} to {}, more than one tick's {one_tick}",
            pair[0],
            pair[1]
        );
    }
    assert!(
        off_the_fraction.is_empty(),
        "the shift left the leg fraction on (tick, fraction, shift): {off_the_fraction:?}"
    );
    let last = offsets.last().copied().expect("ticks were recorded");
    assert!(
        (last - 0.2).abs() < 1e-3,
        "the lean should settle 0.2 m out, at {last}"
    );
}

/// How far the eye sits right of its unleaned place at yaw 0 (right is -X), in metres.
fn eye_out_to_the_right(sim: &SearchlightSim) -> f32 {
    sim.player().eye_position().x - sim.player_eye().x
}

/// The roll of the view in radians, positive right.
fn view_roll(sim: &SearchlightSim) -> f32 {
    sim.player_lean().roll(&sim.lean_view_tuning())
}

fn prone_command_leaning(side: Option<LeanSide>) -> SearchlightCommand {
    SearchlightCommand {
        prone: true,
        lean: side,
        ..SearchlightCommand::default()
    }
}
#[test]
fn standing_up_from_prone_with_a_held_lean_blends_shift_and_roll_up_without_a_jump() {
    let mut sim = prone_on(flat_floor());
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    let held = leaning(Some(LeanSide::Right));
    let mut shifts = vec![eye_out_to_the_right(&sim)];
    let mut rolls = vec![view_roll(&sim)];

    sim.tick(&prone_command_leaning(Some(LeanSide::Right)), DT);
    for _ in 0..(PRONE_TICKS + CROUCH_TICKS + 10) {
        shifts.push(eye_out_to_the_right(&sim));
        rolls.push(view_roll(&sim));
        sim.tick(&held, DT);
    }

    let shift_step = 0.15 / PRONE_TICKS as f32 + 5e-4;
    let roll_step = 6.0_f32.to_radians() / PRONE_TICKS as f32 + 5e-4;
    for (tick, pair) in shifts.windows(2).enumerate() {
        assert!(
            pair[1] >= pair[0] - 1e-4,
            "tick {tick}: shift fell {pair:?}"
        );
        assert!(
            pair[1] - pair[0] <= shift_step,
            "tick {tick}: shift jumped {pair:?}, more than {shift_step}"
        );
    }
    for (tick, pair) in rolls.windows(2).enumerate() {
        assert!(pair[1] >= pair[0] - 1e-4, "tick {tick}: roll fell {pair:?}");
        assert!(
            pair[1] - pair[0] <= roll_step,
            "tick {tick}: roll jumped {pair:?}, more than {roll_step}"
        );
    }
    assert!((shifts[0] - 0.2).abs() < 1e-3, "starts at {}", shifts[0]);
    assert!((rolls[0] - 6.0_f32.to_radians()).abs() < 1e-3);
    let (shift, roll) = (shifts[shifts.len() - 1], rolls[rolls.len() - 1]);
    assert!((shift - 0.35).abs() < 1e-3, "ends at {shift}");
    assert!(
        (roll - 12.0_f32.to_radians()).abs() < 1e-3,
        "ends at {roll}"
    );
}

#[test]
fn a_prone_left_lean_mirrors_the_right() {
    let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let mut sim = prone_on(flat_floor());
    let at_rest = sim.player_eye();

    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

    let moved = sim.player_eye() - at_rest;
    assert!(
        moved.distance(Vec3::new(0.2, 0.0, 0.0)) < 0.01,
        "left is +X at yaw 0: {moved:?}"
    );
    assert!(
        (view_roll(&sim) + 6.0_f32.to_radians()).abs() < 1e-4,
        "rolled toward the left: {}",
        view_roll(&sim)
    );
    assert_eq!(
        struck_from_the_feet(&sim, prone[0].offset + Vec3::new(0.2, 0.0, 0.0)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "a ray at the head 0.2 m to the left"
    );
    assert_ne!(
        struck_from_the_feet(&sim, prone[0].offset),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the head was still where the body is not leaned"
    );
}

#[test]
fn a_prone_lean_follows_the_players_facing() {
    let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
    let mut sim = turned(prone_on(flat_floor()), FRAC_PI_2);
    let at_rest = sim.player_eye();

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    // Facing +X, right is +Z.
    let moved = sim.player_eye() - at_rest;
    assert!(
        moved.distance(Vec3::new(0.0, 0.0, 0.2)) < 0.01,
        "the eye moved {moved:?}"
    );
    assert_eq!(
        struck_from_the_feet(&sim, prone[0].offset + Vec3::new(-0.2, 0.0, 0.0)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "a ray at the head 0.2 m along the body's right"
    );
    assert_ne!(
        struck_from_the_feet(&sim, prone[0].offset),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "the head was still where the body is not leaned"
    );
}

#[test]
fn a_prone_player_behind_a_1_4_m_crate_stays_unseen_leaning_either_way() {
    let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
    let prone_leaning = |boxes: &[(Vec3, Vec3)], side: LeanSide| {
        let mut sim = prone_scene_aiming_at(boxes, BodyPart::Torso);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
        assert!((sim.player_lean().amount().abs() - 1.0).abs() < 1e-4);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        sim
    };
    for side in [LeanSide::Left, LeanSide::Right] {
        let mut behind = prone_leaning(&[crate_box], side);
        let mut in_the_open = prone_leaning(&[], side);

        let hidden = run_leaning(&mut behind, Some(side), 90);
        let exposed = run_leaning(&mut in_the_open, Some(side), 90);

        assert_eq!(enemy_fired_count(&hidden), 0, "{side:?}: {hidden:?}");
        assert!(parts_hit(&hidden).is_empty(), "{side:?}: {hidden:?}");
        assert!(
            enemy_fired_count(&exposed) >= 1,
            "{side:?}: with no crate the enemy never saw the prone player: {exposed:?}"
        );
    }
}

#[test]
fn a_wall_on_the_left_does_not_shorten_a_prone_lean_to_the_right() {
    const FACE: f32 = 0.5;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // At yaw 0 the player's left is +X.
    let wall = (Vec3::new(FACE, 0.0, -5.0), Vec3::new(FACE + 1.0, 4.0, 5.0));
    let mut sim = prone_on(world_with(&[floor, wall]));
    let crawl_left = SearchlightCommand {
        movement: CharacterCommand {
            right: -1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    hold(&mut sim, &crawl_left, 16);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let gap = FACE - sim.player().position.x;
    assert!(
        (0.26..0.34).contains(&gap),
        "the lying player should rest 0.26 to 0.34 m from the wall, at {gap}"
    );

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    assert!(
        (sim.player_lean().amount() - 1.0).abs() < 1e-4,
        "the wall on the far side clamped the lean to {}",
        sim.player_lean().amount()
    );
    assert!(
        (eye_out_to_the_right(&sim) - 0.2).abs() < 1e-3,
        "the eye is {} m out",
        eye_out_to_the_right(&sim)
    );
}

#[test]
fn a_thin_post_beside_the_prone_arm_holds_the_lean_short_of_it() {
    const FACE: f32 = 0.35;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // 5 cm thin, 0.25 m high, beside the lying arm's depth; right is -X at yaw 0. The eye is
    // 0.35 m up, over it, and a standing arm's samples are higher and nearer the hips.
    let post = (
        Vec3::new(-FACE - 0.05, 0.0, 0.3),
        Vec3::new(-FACE, 0.25, 0.5),
    );
    let mut sim = prone_on(world_with(&[floor, post]));

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    assert!(
        amount > 0.1 && amount < 0.6,
        "the lean should stop where the arm reaches the post, at {amount}"
    );
    let state = sim.player();
    for volume in sim.player_hit_volumes() {
        let in_the_post = volume_corners(volume).into_iter().any(|corner| {
            let at = state.position + corner;
            // In the post or pushed through it below its top.
            at.x < -FACE + 1e-3 && (0.3..0.5).contains(&at.z) && at.y < 0.25
        });
        assert!(
            !in_the_post,
            "a corner of {:?} is in or through the post at a lean of {amount}",
            volume.tag
        );
    }
}

#[test]
fn a_thin_plank_beside_a_prone_player_lets_the_lean_reach_its_full_shift() {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // The lying arm leaned out reaches 0.45 m; a standing arm's would reach 0.6.
    let plank = (Vec3::new(-0.60, 0.0, -5.0), Vec3::new(-0.55, 4.0, 5.0));
    let mut sim = prone_on(world_with(&[floor, plank]));

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    assert!(
        (sim.player_lean().amount() - 1.0).abs() < 1e-4,
        "the plank clamped the lean to {}",
        sim.player_lean().amount()
    );
    assert!(
        (eye_out_to_the_right(&sim) - 0.2).abs() < 1e-3,
        "the eye is {} m out",
        eye_out_to_the_right(&sim)
    );
}

#[test]
fn a_thin_partition_level_with_the_crouched_arm_holds_the_lean_short_of_it() {
    const FACE: f32 = 0.5;
    const TOP: f32 = 0.85;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // 5 cm thin and below the crouched eye (1.05 m), over the crouched torso and arm (0.4 to
    // 0.9 m); right is -X at yaw 0.
    let partition = (
        Vec3::new(-FACE - 0.05, 0.0, -5.0),
        Vec3::new(-FACE, TOP, 5.0),
    );
    let mut sim = crouched_on(world_with(&[floor, partition]));

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    assert!(
        amount > 0.1 && amount < 0.6,
        "the lean should stop where the arm reaches the partition, at {amount}"
    );
    let state = sim.player();
    for volume in sim.player_hit_volumes() {
        let in_the_partition = volume_corners(volume).into_iter().any(|corner| {
            let at = state.position + corner;
            // In the partition or pushed through it below its top.
            at.x < -FACE + 1e-3 && at.y < TOP
        });
        assert!(
            !in_the_partition,
            "a corner of {:?} is in or through the partition at a lean of {amount}",
            volume.tag
        );
    }
}

#[test]
fn a_low_thin_partition_level_with_the_crouched_arm_holds_the_lean_short_of_it() {
    const FACE: f32 = 0.5;
    const TOP: f32 = 0.4;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // 5 cm thin, level with the crouched arm's lower end and far below the eye, so only the
    // posed arm's room stops the lean; right is -X at yaw 0.
    let partition = (
        Vec3::new(-FACE - 0.05, 0.0, -5.0),
        Vec3::new(-FACE, TOP, 5.0),
    );
    let mut sim = crouched_on(world_with(&[floor, partition]));

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    let state = sim.player();
    for volume in sim.player_hit_volumes() {
        let in_the_partition = volume_corners(volume).into_iter().any(|corner| {
            let at = state.position + corner;
            at.x < -FACE + 1e-3 && at.y < TOP
        });
        assert!(
            !in_the_partition,
            "a corner of {:?} is in or through the low partition at a lean of {amount}",
            volume.tag
        );
    }
}

#[test]
fn a_thin_parapet_below_the_crouched_torso_lets_the_lean_reach_its_full_shift() {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    // 0.3 m high: under the leaned torso and arm, whose lowest corners stay above 0.36 m.
    let parapet = (Vec3::new(-0.55, 0.0, -5.0), Vec3::new(-0.5, 0.3, 5.0));
    let mut sim = crouched_on(world_with(&[floor, parapet]));

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    assert!(
        (sim.player_lean().amount() - 1.0).abs() < 1e-4,
        "the parapet clamped the lean to {}",
        sim.player_lean().amount()
    );
    assert!(
        (eye_out_to_the_right(&sim) - 0.35).abs() < 1e-3,
        "the eye is {} m out",
        eye_out_to_the_right(&sim)
    );
}

#[test]
fn a_lean_begun_part_way_through_the_prone_leg_never_passes_the_crouched_shift() {
    let mut sim = settled_for_prone_on(flat_floor());
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    let held = leaning(Some(LeanSide::Right));
    let mut samples = Vec::new();

    sim.tick(&prone_press(), DT);
    for tick in 1..(PRONE_TICKS + SETTLE_TICKS) {
        let command = if tick < 20 { idle() } else { held };
        sim.tick(&command, DT);
        samples.push((tick, sim.player_lean().amount(), eye_out_to_the_right(&sim)));
    }

    for &(tick, amount, out) in &samples {
        assert!(
            out <= amount * 0.35 + 1e-3,
            "tick {tick}: the eye is {out} m out at a lean of {amount}, past the crouched \
                 shift"
        );
        assert!(out >= -1e-3, "tick {tick}: the eye went left: {out}");
    }
    let &(_, amount, out) = samples.last().expect("ticks were sampled");
    assert!((amount - 1.0).abs() < 1e-4, "the lean ended at {amount}");
    assert!((out - 0.2).abs() < 1e-3, "the lean settled {out} m out");
    assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
}

#[test]
fn the_muzzle_rolls_with_the_lean_of_the_stance() {
    // (the stance's sim, the roll of a full lean expected in degrees)
    let rows = [
        ("crouched", crouched_on(flat_floor()), 12.0_f32),
        ("prone", prone_on(flat_floor()), 6.0_f32),
    ];

    for (stance, mut sim, degrees) in rows {
        let angle = |sim: &SearchlightSim| {
            let offset = sim.muzzle_position(Vec3::ZERO, Vec3::Z);
            offset.y.atan2(offset.x)
        };
        let upright = angle(&sim);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let rolled = (angle(&sim) - upright).abs().to_degrees();
        assert!(
            (rolled - degrees).abs() < 0.1,
            "{stance}: the muzzle rolled {rolled} degrees, expected {degrees}"
        );
    }
}

use super::test_fixtures::{
    animator, busy, drawn, held, lean_tuning, load, magazine, moved, node, posed, rifle,
};
use super::*;
use crate::tuning::{SHIPPED_BODY, SHIPPED_HELD_BODY, SHIPPED_LEAN};

#[test]
fn rifle_grip_r_sits_on_hold_r() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);

    let pose = posed(&body, &animator, &busy());
    let other = posed(&body, &animator, &drawn(-0.4, Lean::default()));
    let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");

    let grip = placed * rifle.node("grip_r").expect("grip_r").rest;
    let hold = pose.world(node(&body, "hold_r"));
    assert!(grip.abs_diff_eq(hold, 1e-4), "{grip:?} vs {hold:?}");
    let hand = pose.world(node(&body, "hand_r"));
    assert!(
        hold.translation.distance(hand.translation) < 0.2,
        "hold_r is at the hand"
    );
    let elsewhere = rifle_transform(&body, &other, &rifle).expect("the rifle has grip_r");
    assert!(moved(placed, elsewhere), "the rifle follows the hand");
}

#[test]
fn a_rifle_without_a_grip_point_is_refused_naming_it() {
    let body = load(PLAYER_BODY);
    let not_a_rifle = magazine();
    let animator = animator(&body);
    let pose = posed(&body, &animator, &busy());

    let refused = rifle_transform(&body, &pose, &not_a_rifle);

    assert_eq!(refused, Err(MissingPoint { node: "grip_r" }));
}

#[test]
fn the_shipped_muzzle_offset_sits_on_the_drawn_rifles_muzzle_at_the_start_of_each_base_clip() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let eye = Vec3::new(0.0, SHIPPED_BODY.standing.eye_height, 0.0);
    let level = Drawn {
        yaw: 0.0,
        pitch: 0.0,
        eye,
        feet: Vec3::ZERO,
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    };
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");
    let config =
        crate::tuning::shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
    let shipped_muzzle = config.muzzle.place(eye, -Vec3::X, Vec3::Y, Vec3::Z);

    for clip in [HeldClip::Idle, HeldClip::Walk] {
        let player = ClipPlayer::new(&body, clip_name(clip), Playback::Loop).expect("the clip");
        let mut animator = Animator::new(player);
        animator.set_aim_chain(aim_chain(&body));
        let pose = frame_pose(&body, &animator, &level, &SHIPPED_HELD_BODY, &SHIPPED_LEAN);
        let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
        let drawn_muzzle = Vec3::from(
            (placed * rifle.node("muzzle").expect("the rifle has a muzzle").rest).translation,
        );

        assert!(
            drawn_muzzle.distance(shipped_muzzle) < 0.01,
            "{}: the drawn muzzle is at {drawn_muzzle:?}, the shipped offset puts it at {shipped_muzzle:?}",
            clip_name(clip)
        );
    }
}

/// The shipped prone eye's height above the floor.
fn prone_eye_height() -> f32 {
    SHIPPED_BODY
        .prone
        .expect("the shipped body goes prone")
        .eye_height
}

/// The shipped crouched eye's height above the floor.
fn crouched_eye_height() -> f32 {
    SHIPPED_BODY
        .crouched
        .expect("the shipped body crouches")
        .eye_height
}

/// A level view from `eye`, the feet on the floor straight under it at height `feet_y`.
fn level_from(eye: Vec3, feet_y: f32, hold: VerticalHold) -> Drawn {
    Drawn {
        eye,
        feet: Vec3::new(eye.x, feet_y, eye.z),
        hold,
        ..drawn(0.0, Lean::default())
    }
}

/// Where `hold_r` and `hold_l` stand relative to `drawn.eye`.
fn hands_from_the_eye(model: &Model, pose: &FramePose, drawn: &Drawn) -> [Vec3; 2] {
    ["hold_r", "hold_l"]
        .map(|name| Vec3::from(pose.world(node(model, name)).translation) - drawn.eye)
}

/// The lowest point of the held rifle and its magazine in `pose`.
fn lowest_of_rifle_and_magazine(body: &Model, pose: &FramePose) -> f32 {
    let rifle = rifle();
    let magazine = magazine();
    let rifle_root = rifle_transform(body, pose, &rifle).expect("the rifle has grip_r");
    let magazine_root =
        magazine_transform(rifle_root, &rifle, &magazine).expect("both points exist");
    [(&rifle, rifle_root), (&magazine, magazine_root)]
        .into_iter()
        .flat_map(|(model, root)| {
            model.placements(root).flat_map(move |(index, placed)| {
                model.meshes()[index]
                    .mesh
                    .positions()
                    .iter()
                    .map(move |&at| placed.transform_point3(Vec3::from(at)).y)
            })
        })
        .fold(f32::INFINITY, f32::min)
}

#[test]
fn the_rifle_sits_the_same_under_the_eye_in_every_stance() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let tuning = HeldBodyTuning {
        crouch_lift: 0.05,
        prone_lift: 0.08,
        ..held()
    };
    let standing_head_y = posed(&body, &animator, &drawn(0.0, Lean::default()))
        .world(node(&body, "head"))
        .translation
        .y;
    let standing_eye = Vec3::new(3.0, standing_head_y, -2.0);
    let standing = level_from(standing_eye, 0.0, VerticalHold::Floor);
    let reference = hands_from_the_eye(
        &body,
        &frame_pose(&body, &animator, &standing, &tuning, &lean_tuning()),
        &standing,
    );
    let rows = [
        ("crouched", crouched_eye_height(), tuning.crouch_lift),
        ("prone", prone_eye_height(), tuning.prone_lift),
    ];

    for (name, eye_height, lift) in rows {
        let drawn = level_from(
            Vec3::new(3.0, eye_height, -2.0),
            0.0,
            VerticalHold::Eye { lift },
        );

        let pose = frame_pose(&body, &animator, &drawn, &tuning, &lean_tuning());

        let hands = hands_from_the_eye(&body, &pose, &drawn);
        for ((hand, standing), point) in hands.into_iter().zip(reference).zip(["r", "l"]) {
            let expected = standing + Vec3::Y * lift;
            assert!(
                hand.distance(expected) < 1e-3,
                "{name} hold_{point} is {hand:?} from the eye, expected {expected:?}"
            );
        }
    }
}

#[test]
fn the_prone_rifle_and_magazine_clear_the_floor() {
    let body = load(PLAYER_BODY);
    let animator = animator(&body);
    let floor = 0.0;
    let eye = Vec3::new(0.0, floor + prone_eye_height(), 0.0);

    for feet_y in [floor - 1.5, floor - 0.9, floor, floor + 0.9] {
        let drawn = level_from(
            eye,
            feet_y,
            VerticalHold::Eye {
                lift: SHIPPED_HELD_BODY.prone_lift,
            },
        );

        let pose = frame_pose(&body, &animator, &drawn, &SHIPPED_HELD_BODY, &SHIPPED_LEAN);

        let lowest = lowest_of_rifle_and_magazine(&body, &pose);
        assert!(
            lowest >= floor,
            "feet at {feet_y}: the rifle reaches {lowest}, below the floor at {floor}"
        );
        assert!(
            lowest < floor + 0.1,
            "feet at {feet_y}: the lowest point {lowest} is not held near the floor"
        );
    }
}

#[test]
fn feet_do_not_move_the_rifle_when_not_standing() {
    let body = load(PLAYER_BODY);
    let rifle = rifle();
    let animator = animator(&body);
    let eye = Vec3::new(1.0, crouched_eye_height(), 2.0);
    let placed = |hold: VerticalHold, feet_y: f32| {
        let drawn = level_from(eye, feet_y, hold);
        let pose = frame_pose(&body, &animator, &drawn, &held(), &lean_tuning());
        rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r")
    };
    let eye_hold = VerticalHold::Eye { lift: 0.02 };

    let on_the_floor = placed(eye_hold, 0.0);
    let below = placed(eye_hold, -0.9);
    let above = placed(eye_hold, 0.9);

    assert!(on_the_floor.abs_diff_eq(below, 1e-4), "feet 0.9 m lower");
    assert!(on_the_floor.abs_diff_eq(above, 1e-4), "feet 0.9 m higher");
    let floored = placed(VerticalHold::Floor, 0.0);
    assert!(
        moved(floored, placed(VerticalHold::Floor, 0.9)),
        "Floor reads the feet, so this test can tell them apart"
    );
}

#[test]
fn magazine_attach_sits_on_the_rifle_magazine_point() {
    let rifle = rifle();
    let magazine = magazine();
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(0.7) * Quat::from_rotation_x(0.2),
        Vec3::new(1.0, 1.2, 2.0),
    );

    let placed = magazine_transform(root, &rifle, &magazine).expect("both points exist");

    let attach = placed * magazine.node("attach").expect("attach").rest;
    let socket = root * rifle.node("magazine").expect("magazine point").rest;
    assert!(attach.abs_diff_eq(socket, 1e-4), "{attach:?} vs {socket:?}");
}

#[test]
fn a_magazine_without_an_attach_point_is_refused_naming_it() {
    let rifle = rifle();

    let refused = magazine_transform(Affine3A::IDENTITY, &rifle, &rifle);

    assert_eq!(refused, Err(MissingPoint { node: "attach" }));
}

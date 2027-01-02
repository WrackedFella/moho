//! The wrist's bend on the drawn body. The placeholder's hold points are not at hand length, so the
//! rule never acts on it; these tests draw the body with both hold points [`HAND_LENGTH`] from the
//! wrists (`test_fixtures`). "Without the rule" is [`wrist_bend::without`].

use std::num::NonZeroU32;

use super::checks::check_low_wrists;
use super::test_fixtures::{
    HAND_LENGTH, animator, body_with_holds_at_hand_length, body_with_holds_on_fingers,
    held_models_at_hand_length, load, model_with_holds_at, moved, node,
};
use super::wrist_bend;
use super::wrist_bend::ArmPoints;
use super::*;
use crate::tuning::{LowStance, SHIPPED_HELD_BODY, SHIPPED_LEAN, low_ready_for, low_stance_for};
use searchlight_rules::Stance as Posture;

/// The most a wrist may bend, in degrees: the rule's 15 and a degree for the passes that stop short.
const LIMIT_DEGREES: f32 = 15.0 + 1.0;

/// How far, in degrees, a hand may be turned from the rifle's angle and still count as not turned.
const NO_TURN_DEGREES: f32 = 0.5;

const DT: f32 = 1.0 / 60.0;

/// How far, in metres, a placement may differ and still be the same place.
const SAME_PLACE: f32 = 5e-3;

const REMOVE_CLIP: &str = "rifle_mag_out";

/// The ticks a reload stage takes in these tests.
const STAGE_TICKS: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stand {
    Standing,
    Crouched,
    /// Lying over a flat floor whose top is at 0 m.
    Prone,
}

impl Stand {
    fn low_stance(self) -> Option<&'static LowStance> {
        match self {
            Self::Standing => None,
            Self::Crouched => low_stance_for(Posture::Crouched),
            Self::Prone => low_stance_for(Posture::Prone),
        }
    }

    fn ground(self) -> Ground {
        match self {
            Self::Prone => Ground {
                heights: [Some(ELBOW_BALL_RADIUS); 2],
                root_y: Some(0.0),
            },
            _ => Ground::NONE,
        }
    }

    /// The rifle `blend` of the way from shouldered to this body's low-ready.
    fn rifle_at(self, blend: f32) -> HeldPose {
        let posture = match self {
            Self::Prone => Posture::Prone,
            _ => Posture::Crouched,
        };
        let ready = low_ready_for(posture);
        HeldPose {
            down: ready.down * blend,
            back: ready.back * blend,
            side: ready.side * blend,
            pitch: ready.pitch * blend,
            yaw: ready.yaw * blend,
            roll: ready.roll * blend,
        }
    }
}

/// The anchors a body of `stand` is drawn with: a prone body hangs its rifle from the view, as the
/// game draws it.
fn anchors(stand: Stand) -> &'static [Anchor] {
    match stand {
        Stand::Prone => &[Anchor::View],
        _ => &[Anchor::View, Anchor::Shoulder],
    }
}

#[derive(Clone, Copy, Debug)]
struct Setup {
    stand: Stand,
    anchor: Anchor,
    /// How far from shouldered to low-ready the rifle is, 0 to 1.
    blend: f32,
}

/// The view pitches, in degrees up, within 45 degrees of level.
fn pitches() -> impl Iterator<Item = f32> {
    (-18..=18).map(|step| step as f32 * 2.5)
}

fn looking(degrees: f32, lean: Lean) -> Drawn {
    Drawn {
        yaw: 0.0,
        pitch: degrees.to_radians(),
        eye: Vec3::new(0.0, 1.63, 0.0),
        feet: Vec3::ZERO,
        lean,
        hold: VerticalHold::Floor,
    }
}

/// The nodes of `model` as `setup` draws them looking `degrees` up, the rifle held at `pose`.
fn draw_posed(
    model: &Model,
    animator: &Animator,
    setup: Setup,
    degrees: f32,
    pose: &HeldPose,
) -> Vec<Affine3A> {
    let drawn = looking(degrees, Lean::default());
    let hang = Hang {
        pose,
        anchor: setup.anchor,
        raised: 1.0 - setup.blend,
        work: None,
    };
    let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);
    match setup.stand.low_stance() {
        None => drawn_nodes_anchored(model, animator, &drawn, tuning, None, hang),
        Some(stance) => {
            let low = low_animator(model, stance);
            let body = LowBody {
                animator: &low,
                place: LowPlace::at(stance, 1.0),
            };
            let ground = setup.stand.ground();
            drawn_nodes_low_anchored_on(
                model,
                animator,
                &body,
                &drawn,
                tuning,
                (None, hang, &ground),
            )
        }
    }
}

fn draw(model: &Model, animator: &Animator, setup: Setup, degrees: f32) -> Vec<Affine3A> {
    let pose = setup.stand.rifle_at(setup.blend);
    draw_posed(model, animator, setup, degrees, &pose)
}

/// `draw`, with the rule and without it.
fn draw_both(
    model: &Model,
    animator: &Animator,
    setup: Setup,
    degrees: f32,
) -> (Vec<Affine3A>, Vec<Affine3A>) {
    (
        draw(model, animator, setup, degrees),
        wrist_bend::without(|| draw(model, animator, setup, degrees)),
    )
}

fn place(nodes: &[Affine3A], index: usize) -> Vec3 {
    Vec3::from(nodes[index].translation)
}

fn hold_index(model: &Model, grip: Grip) -> usize {
    node_index(model, grip.hold).expect("the body has its hold points")
}

/// How far each wrist bends, in degrees, `[left, right]`: the angle between the forearm (elbow to
/// wrist) and the hand's direction on the rifle (wrist to hold point).
fn bends(model: &Model, nodes: &[Affine3A]) -> [f32; 2] {
    [
        (Bone::LowerArmL, Bone::HandL, LEFT_HAND),
        (Bone::LowerArmR, Bone::HandR, RIFLE_HAND),
    ]
    .map(|(lower, hand, grip)| {
        let elbow = place(nodes, bone(model, lower));
        let wrist = place(nodes, bone(model, hand));
        let hold = place(nodes, hold_index(model, grip));
        (wrist - elbow).angle_between(hold - wrist).to_degrees()
    })
}

/// How far, in degrees, each hand is turned from the rifle's angle, `[left, right]`: the angle
/// between the hand's own turn carried to its hold point and the hold point's turn. The hold points
/// are children of the hands, so it is 0 while the hand keeps the rifle's angle.
fn turns(model: &Model, nodes: &[Affine3A]) -> [f32; 2] {
    let rotation = |transform: Affine3A| transform.to_scale_rotation_translation().1;
    [(Bone::HandL, LEFT_HAND), (Bone::HandR, RIFLE_HAND)].map(|(hand, grip)| {
        let hold = hold_index(model, grip);
        let carried = rotation(nodes[bone(model, hand)]) * rotation(model.nodes()[hold].rest);
        carried.angle_between(rotation(nodes[hold])).to_degrees()
    })
}

fn hold_places(model: &Model, nodes: &[Affine3A]) -> [Vec3; 2] {
    [LEFT_HAND, RIFLE_HAND].map(|grip| place(nodes, hold_index(model, grip)))
}

fn worst(bends: [f32; 2]) -> f32 {
    bends[0].max(bends[1])
}

/// The rule is what keeps the wrists in line: drawn without it the worst bend was `without` degrees,
/// over the limit, and with it `with`.
#[track_caller]
fn assert_the_rule_acts(with: f32, without: f32, what: &str) {
    assert!(
        with <= LIMIT_DEGREES,
        "{what}: a wrist bends {with} degrees, over the {LIMIT_DEGREES} limit"
    );
    assert!(
        without > LIMIT_DEGREES,
        "{what}: without the rule the worst bend is only {without} degrees, so the case tests \
         nothing"
    );
}

const BODIES: [(&str, Stand, f32); 4] = [
    ("standing shouldered", Stand::Standing, 0.0),
    ("crouched shouldered", Stand::Crouched, 0.0),
    ("prone shouldered", Stand::Prone, 0.0),
    ("standing lowered", Stand::Standing, 1.0),
];

#[test]
fn no_wrist_bends_past_the_limit_within_45_degrees_of_level() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    for (name, stand, blend) in BODIES {
        for &anchor in anchors(stand) {
            let setup = Setup {
                stand,
                anchor,
                blend,
            };
            let mut worst_with = 0.0_f32;
            let mut worst_without = 0.0_f32;

            for degrees in pitches() {
                let (on, off) = draw_both(&full, &held, setup, degrees);

                let [left, right] = bends(&full, &on);
                assert!(
                    left <= LIMIT_DEGREES && right <= LIMIT_DEGREES,
                    "{name}, {anchor:?}, looking {degrees} degrees up: the wrists bend {left} and \
                     {right} degrees, over the {LIMIT_DEGREES} limit"
                );
                worst_with = worst_with.max(left).max(right);
                worst_without = worst_without.max(worst(bends(&full, &off)));
            }

            assert_the_rule_acts(worst_with, worst_without, &format!("{name}, {anchor:?}"));
        }
    }
}

#[test]
fn the_hands_stay_on_their_grip_points() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    for (name, stand, blend) in BODIES {
        for &anchor in anchors(stand) {
            let setup = Setup {
                stand,
                anchor,
                blend,
            };
            let mut worst_with = 0.0_f32;
            let mut worst_without = 0.0_f32;

            for degrees in pitches() {
                let (on, off) = draw_both(&full, &held, setup, degrees);

                let what = format!("{name}, {anchor:?}, looking {degrees} degrees up");
                for (side, (with, without)) in ["left", "right"].into_iter().zip(
                    hold_places(&full, &on)
                        .into_iter()
                        .zip(hold_places(&full, &off)),
                ) {
                    assert!(
                        with.distance(without) <= SAME_PLACE,
                        "{what}: the {side} grip point is {} m from where it was",
                        with.distance(without)
                    );
                }
                for (side, (hand, grip)) in [
                    ("left", (Bone::HandL, LEFT_HAND)),
                    ("right", (Bone::HandR, RIFLE_HAND)),
                ] {
                    let wrist = place(&on, bone(&full, hand));
                    let hold = place(&on, hold_index(&full, grip));
                    assert!(
                        (wrist.distance(hold) - HAND_LENGTH).abs() <= 2e-3,
                        "{what}: the {side} hand is {} m from its grip point, not {HAND_LENGTH}",
                        wrist.distance(hold)
                    );
                }
                worst_with = worst_with.max(worst(bends(&full, &on)));
                worst_without = worst_without.max(worst(bends(&full, &off)));
            }

            assert_the_rule_acts(worst_with, worst_without, &format!("{name}, {anchor:?}"));
        }
    }
}

/// The body of `model` reloading: the reload clip `clip` played `tick` ticks over the upper body of
/// its idle.
fn reloading_at(model: &Model, clip: &str, tick: u32) -> Animator {
    let mut animator = animator(model);
    let ticks = NonZeroU32::new(STAGE_TICKS).expect("a stage runs for ticks");
    play_upper_body_action(model, &mut animator, clip, ticks);
    for _ in 0..tick {
        animator.advance(model, DT);
    }
    animator
}

/// The first-person pose of `model` looking `degrees` up with `animator` under the body.
fn first_person(model: &Model, animator: &Animator, degrees: f32) -> FramePose {
    frame_pose_held(
        model,
        animator,
        &looking(degrees, Lean::default()),
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        &HeldPose::SHOULDERED,
    )
}

#[test]
fn a_reload_draws_the_magazine_where_it_was() {
    let held = held_models_at_hand_length();
    let grab = GrabOffset::load(&held).expect("the models have their points");
    let mut worst_with = 0.0_f32;
    let mut worst_without = 0.0_f32;

    for (stage, tick) in [
        (Stage::Remove, 24),
        (Stage::Remove, 36),
        (Stage::Seat, 12),
        (Stage::Seat, 36),
    ] {
        let animator = reloading_at(&held.body, reload_clip(stage), tick);
        for degrees in [-30.0, 0.0, 30.0] {
            let view = Some(ReloadView {
                stage,
                elapsed: tick,
                ticks: STAGE_TICKS,
            });
            let magazine = |pose: &FramePose| {
                let rifle = rifle_transform(&held.body, pose, &held.rifle).expect("grip_r");
                magazine_place(&held, &grab, pose, view, true, rifle)
                    .expect("the models have their points")
                    .expect("the hand holds a magazine")
            };

            let on = first_person(&held.body, &animator, degrees);
            let off = wrist_bend::without(|| first_person(&held.body, &animator, degrees));

            let what = format!("{stage:?} at tick {tick}, looking {degrees} degrees up");
            let (with, without) = (magazine(&on), magazine(&off));
            assert!(
                with.abs_diff_eq(without, SAME_PLACE),
                "{what}: the magazine is drawn at {with:?}, it was at {without:?}"
            );
            worst_with = worst_with.max(worst(bends(&held.body, on.nodes())));
            worst_without = worst_without.max(worst(bends(&held.body, off.nodes())));
        }
    }

    assert_the_rule_acts(worst_with, worst_without, "the reload");
}

#[test]
fn the_magazine_hangs_from_the_hold_point_not_the_hand() {
    let held = held_models_at_hand_length();
    let grab = GrabOffset::load(&held).expect("the models have their points");
    let clip = held.body.clip(REMOVE_CLIP).expect("the body has the clip");
    let time = held.body.clips()[clip].duration() * 0.5;
    let straight = FramePose::standing(Affine3A::IDENTITY, &held.body.pose(clip, time));
    let hand = node(&held.body, "hand_l");
    let pivot = Vec3::from(straight.nodes()[hand].translation);
    let turn = Affine3A::from_translation(pivot)
        * Affine3A::from_quat(Quat::from_rotation_x(0.5))
        * Affine3A::from_translation(-pivot);
    let mut nodes = straight.nodes().to_vec();
    nodes[hand] = turn * nodes[hand];
    let turned = FramePose::from_nodes(straight.root(), nodes);
    assert!(
        moved(straight.nodes()[hand], turned.nodes()[hand]),
        "the hand did not turn, so the case tests nothing"
    );
    let view = Some(ReloadView {
        stage: Stage::Seat,
        elapsed: 0,
        ticks: STAGE_TICKS,
    });
    let magazine = |pose: &FramePose| {
        let rifle = rifle_transform(&held.body, pose, &held.rifle).expect("grip_r");
        magazine_place(&held, &grab, pose, view, false, rifle)
            .expect("the models have their points")
            .expect("the hand holds the new magazine")
    };

    let (before, after) = (magazine(&straight), magazine(&turned));

    assert!(
        before.abs_diff_eq(after, SAME_PLACE),
        "the magazine moved with the hand's turn: {before:?} and {after:?}"
    );
}

#[test]
fn the_working_hand_keeps_the_wrist_limit_through_a_reload() {
    let full = body_with_holds_at_hand_length(BODY);
    let mut worst_with = 0.0_f32;
    let mut worst_without = 0.0_f32;

    for clip in [
        reload_clip(Stage::Remove),
        reload_clip(Stage::Seat),
        reload_clip(Stage::Charge),
        "rifle_check",
    ] {
        for tick in [6, 12, 18, 24, 30, 36, 42] {
            let animator = reloading_at(&full, clip, tick);
            for degrees in [-30.0, 0.0, 30.0] {
                let setup = Setup {
                    stand: Stand::Standing,
                    anchor: Anchor::View,
                    blend: 0.0,
                };

                let (on, off) = draw_both(&full, &animator, setup, degrees);

                let left = bends(&full, &on)[0];
                assert!(
                    left <= LIMIT_DEGREES,
                    "{clip} at tick {tick}, looking {degrees} degrees up: the left wrist bends \
                     {left} degrees"
                );
                worst_with = worst_with.max(left);
                worst_without = worst_without.max(bends(&full, &off)[0]);
            }
        }
    }

    assert_the_rule_acts(
        worst_with,
        worst_without,
        "the left hand through the reloads",
    );
}

/// `full` walking in `clip`, `steps` of `step` seconds in.
fn walking(full: &Model, clip: HeldClip, steps: u32, step: f32) -> Animator {
    let mut walking = animator(full);
    walking
        .base_mut()
        .play(full, clip_name(clip), Playback::Loop)
        .expect("the body walks");
    for _ in 0..steps {
        walking.advance(full, step);
    }
    walking
}

/// An enemy's nodes: its body seen from outside, the rifle shouldered and hung from the shoulder.
fn enemy_nodes(
    full: &Model,
    walking: &Animator,
    still: &StillHolds,
    degrees: f32,
) -> Vec<Affine3A> {
    let pose = HeldPose::SHOULDERED;
    let hang = Hang {
        pose: &pose,
        anchor: Anchor::Shoulder,
        raised: 1.0,
        work: None,
    };
    drawn_nodes_anchored_with(
        full,
        walking,
        &looking(degrees, Lean::default()),
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        None,
        (hang, Some(still)),
    )
}

const GAITS: [HeldClip; 4] = [
    HeldClip::Walk,
    HeldClip::JogSlow,
    HeldClip::Jog,
    HeldClip::Run,
];

#[test]
fn a_walking_body_seen_from_outside_keeps_the_wrist_limit() {
    let full = body_with_holds_at_hand_length(BODY);
    let still = StillHolds::load(&full);
    let mut worst_with = 0.0_f32;
    let mut worst_without = 0.0_f32;

    for clip in GAITS {
        for steps in 0..30 {
            let walking = walking(&full, clip, steps, 0.04);
            for degrees in [-20.0, 0.0, 20.0] {
                let on = enemy_nodes(&full, &walking, &still, degrees);
                let off = wrist_bend::without(|| enemy_nodes(&full, &walking, &still, degrees));

                let [left, right] = bends(&full, &on);
                assert!(
                    left <= LIMIT_DEGREES && right <= LIMIT_DEGREES,
                    "{clip:?} {steps} steps in, looking {degrees} degrees up: the wrists bend \
                     {left} and {right} degrees"
                );
                worst_with = worst_with.max(left).max(right);
                worst_without = worst_without.max(worst(bends(&full, &off)));
            }
        }
    }

    assert_the_rule_acts(worst_with, worst_without, "the walking body");
}

/// The rifle's muzzle, in the world: where it is and the way it points.
fn muzzle(held: &HeldModels, body: &Model, pose: &FramePose) -> (Vec3, Vec3) {
    let rifle = rifle_transform(body, pose, &held.rifle).expect("the rifle has grip_r");
    let muzzle = rifle
        * held
            .rifle
            .node("muzzle")
            .expect("the rifle has a muzzle")
            .rest;
    (
        Vec3::from(muzzle.translation),
        muzzle.transform_vector3(Vec3::Z).normalize(),
    )
}

#[test]
fn bending_wrists_change_no_round() {
    let held = held_models_at_hand_length();
    let mut worst_with = 0.0_f32;
    let mut worst_without = 0.0_f32;
    let lowered = Stand::Crouched.rifle_at(1.0);
    let rifles = [("shouldered", HeldPose::SHOULDERED), ("lowered", lowered)];

    for (what, pose) in &rifles {
        for degrees in [-45.0, -20.0, 0.0, 20.0, 45.0] {
            let drawn = looking(degrees, Lean::default());
            let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);
            let animator = animator(&held.body);
            let drawn_with = || frame_pose_held(&held.body, &animator, &drawn, tuning, pose);

            let on = drawn_with();
            let off = wrist_bend::without(drawn_with);

            let (at, aim) = muzzle(&held, &held.body, &on);
            let (was_at, was_aim) = muzzle(&held, &held.body, &off);
            assert!(
                at.distance(was_at) <= 1e-3,
                "{what}, looking {degrees} degrees up: the rounds start {} m from where they did",
                at.distance(was_at)
            );
            assert!(
                aim.angle_between(was_aim).to_degrees() <= 0.05,
                "{what}, looking {degrees} degrees up: the bore turned {} degrees",
                aim.angle_between(was_aim).to_degrees()
            );
            worst_with = worst_with.max(worst(bends(&held.body, on.nodes())));
            worst_without = worst_without.max(worst(bends(&held.body, off.nodes())));
        }
    }

    assert_the_rule_acts(worst_with, worst_without, "the drawn rounds");
    assert_eq!(
        bore_check(&super::test_fixtures::held_models(), &BobRun::shipped()),
        Ok(())
    );
}

/// A way to draw a body looking `degrees` up: its pose and the model it is of.
type Draw<'a> = Box<dyn Fn(f32) -> (FramePose, &'a Model) + 'a>;

#[test]
fn the_rifle_is_drawn_where_it_was_with_the_rule_off() {
    let held = held_models_at_hand_length();
    let still = StillHolds::load(&held.full_body);
    let running = walking(&held.full_body, HeldClip::Run, 7, 0.04);
    let idle = animator(&held.body);
    let observer = animator(&held.full_body);
    let seen: [(&str, Draw); 3] = [
        (
            "first person",
            Box::new(|degrees| (first_person(&held.body, &idle, degrees), &*held.body)),
        ),
        (
            "observer",
            Box::new(|degrees| {
                let setup = Setup {
                    stand: Stand::Standing,
                    anchor: Anchor::Shoulder,
                    blend: 0.0,
                };
                let nodes = draw(&held.full_body, &observer, setup, degrees);
                (
                    FramePose::from_nodes(Affine3A::IDENTITY, nodes),
                    &*held.full_body,
                )
            }),
        ),
        (
            "enemy",
            Box::new(|degrees| {
                let nodes = enemy_nodes(&held.full_body, &running, &still, degrees);
                (
                    FramePose::from_nodes(Affine3A::IDENTITY, nodes),
                    &*held.full_body,
                )
            }),
        ),
    ];

    for (name, drawn) in &seen {
        let mut worst_with = 0.0_f32;
        let mut worst_without = 0.0_f32;
        for degrees in [-45.0, -20.0, 0.0, 20.0, 45.0] {
            let (on, body) = drawn(degrees);
            let (off, _) = wrist_bend::without(|| drawn(degrees));

            let rifle = rifle_transform(body, &on, &held.rifle).expect("the rifle has grip_r");
            let was = rifle_transform(body, &off, &held.rifle).expect("the rifle has grip_r");
            assert!(
                rifle.abs_diff_eq(was, 1e-3),
                "{name}, looking {degrees} degrees up: the rifle is drawn at {rifle:?}, it was at \
                 {was:?}"
            );
            worst_with = worst_with.max(worst(bends(body, on.nodes())));
            worst_without = worst_without.max(worst(bends(body, off.nodes())));
        }
        assert_the_rule_acts(worst_with, worst_without, name);
    }
}

/// The rifle held so the right grip point is `distance` metres from the right shoulder, on the line
/// it lies along in the standing still pose of `model`.
fn grip_at(model: &Model, distance: f32) -> HeldPose {
    let mut still = animator(model);
    still.set_aim_pitch(0.0);
    still.set_aim_yaw(0.0);
    let nodes = still.pose(model).nodes().to_vec();
    let along =
        place(&nodes, hold_index(model, RIFLE_HAND)) - place(&nodes, bone(model, Bone::UpperArmR));
    let shift = along.normalize() * distance - along;
    HeldPose {
        down: -shift.y,
        back: -shift.z,
        side: shift.x,
        pitch: 0.0,
        yaw: 0.0,
        roll: 0.0,
    }
}

/// The body hung from its shoulder, looking level, with the rifle's grip `distance` from the right
/// shoulder: its nodes and how far the grip really is.
fn with_grip_at(model: &Model, animator: &Animator, distance: f32) -> (Vec<Affine3A>, f32) {
    let setup = Setup {
        stand: Stand::Standing,
        anchor: Anchor::Shoulder,
        blend: 0.0,
    };
    let nodes = draw_posed(model, animator, setup, 0.0, &grip_at(model, distance));
    let shoulder = place(&nodes, bone(model, Bone::UpperArmR));
    let at = place(&nodes, hold_index(model, RIFLE_HAND)).distance(shoulder);
    (nodes, at)
}

#[test]
fn a_grip_at_the_shoulder_fades_the_rule_out() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    let turn_at = |distance: f32| {
        let (nodes, at) = with_grip_at(&full, &held, distance);
        assert!(
            (at - distance).abs() <= 0.01,
            "the grip is {at} m from the shoulder, not {distance} m"
        );
        (turns(&full, &nodes)[1], bends(&full, &nodes)[1])
    };

    let (far_turn, far_bend) = turn_at(0.24);
    let (full_turn, _) = turn_at(0.16);
    let (half_turn, _) = turn_at(0.13);
    let (gone_turn, _) = turn_at(0.10);
    let (near_turn, _) = turn_at(0.05);

    assert!(
        far_turn >= 2.0 && far_bend <= LIMIT_DEGREES,
        "24 cm out the rule turns the hand {far_turn} degrees, leaving a bend of {far_bend}"
    );
    assert!(
        full_turn >= 2.0,
        "at 16 cm the rule is in full, yet it turns the hand only {full_turn} degrees"
    );
    assert!(
        half_turn > 0.2 && half_turn < full_turn,
        "at 13 cm the rule is half in: it turns the hand {half_turn} degrees, and {full_turn} at \
         16 cm"
    );
    assert!(
        gone_turn <= NO_TURN_DEGREES && near_turn <= NO_TURN_DEGREES,
        "at 10 cm and closer the rule is gone: it turns the hand {gone_turn} and {near_turn} \
         degrees"
    );
}

#[test]
fn no_elbow_jumps_as_a_grip_passes_the_shoulder() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);
    let elbow = bone(&full, Bone::LowerArmR);
    let far = with_grip_at(&full, &held, 0.25).0;
    assert!(
        turns(&full, &far)[1] >= 2.0,
        "the rule does not turn the hand where the sweep starts, so the case tests nothing"
    );
    let mut previous = place(&far, elbow);
    let mut biggest = 0.0_f32;

    for millimetres in (40..250).rev() {
        let distance = millimetres as f32 / 1000.0;
        let (nodes, _) = with_grip_at(&full, &held, distance);

        let now = place(&nodes, elbow);
        let step = now.distance(previous);
        biggest = biggest.max(step);
        assert!(
            step <= 0.02,
            "the elbow moved {step} m as the grip came to {distance} m from the shoulder"
        );
        previous = now;
    }

    assert!(biggest > 0.0, "the sweep moved no elbow");
}

fn all_finite(nodes: &[Affine3A]) -> bool {
    nodes
        .iter()
        .all(|node| node.to_cols_array().iter().all(|part| part.is_finite()))
}

/// [`draw`] with the view leaning `lean`.
fn draw_leaning(
    model: &Model,
    animator: &Animator,
    setup: Setup,
    degrees: f32,
    lean: Lean,
) -> Vec<Affine3A> {
    let pose = setup.stand.rifle_at(setup.blend);
    let drawn = looking(degrees, lean);
    let hang = Hang {
        pose: &pose,
        anchor: setup.anchor,
        raised: 1.0 - setup.blend,
        work: None,
    };
    let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);
    match setup.stand.low_stance() {
        None => drawn_nodes_anchored(model, animator, &drawn, tuning, None, hang),
        Some(stance) => {
            let low = low_animator(model, stance);
            let body = LowBody {
                animator: &low,
                place: LowPlace::at(stance, 1.0),
            };
            let ground = setup.stand.ground();
            drawn_nodes_low_anchored_on(
                model,
                animator,
                &body,
                &drawn,
                tuning,
                (None, hang, &ground),
            )
        }
    }
}

/// The five leans: none, full and two fifths of the way to each side.
fn leans() -> [(&'static str, Lean); 5] {
    let part = |side, share: f32| {
        Lean::default().step(
            Some(side),
            LeanReach::FULL,
            share * SHIPPED_LEAN.blend_seconds,
            &SHIPPED_LEAN,
        )
    };
    [
        ("no lean", Lean::default()),
        ("full left", Lean::full(LeanSide::Left)),
        ("full right", Lean::full(LeanSide::Right)),
        ("40 % left", part(LeanSide::Left, 0.4)),
        ("40 % right", part(LeanSide::Right, 0.4)),
    ]
}

#[test]
fn every_drawn_node_is_finite_at_the_steepest_views_in_every_lean() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    for (name, stand, blend) in BODIES {
        for &anchor in anchors(stand) {
            let setup = Setup {
                stand,
                anchor,
                blend,
            };
            for (lean_name, lean) in leans() {
                for degrees in [-89.9, -88.0, 88.0, 89.9] {
                    let nodes = draw_leaning(&full, &held, setup, degrees, lean);

                    assert!(
                        all_finite(&nodes),
                        "{name}, {anchor:?}, {lean_name}, looking {degrees} degrees up: a node \
                         is not finite"
                    );
                }
            }
        }
    }
}

/// An arm from a shoulder at the origin, its grip `distance` ahead, its hand `length` from the wrist
/// and lying along `hand`.
fn arm_with(grip: Vec3, hand: Vec3, length: f32) -> ArmPoints {
    ArmPoints {
        shoulder: Vec3::ZERO,
        grip,
        hand,
        hand_length: length,
        bones: (0.28, 0.27),
        rest: crate::tuning::SHIPPED_PRONE_ELBOW_REST,
        side: 1.0,
        surface: None,
    }
}

const SHIPPED: crate::tuning::WristBend = crate::tuning::SHIPPED_WRIST_BEND;

#[test]
fn the_fade_is_in_full_at_16_cm_gone_at_10_and_half_at_13() {
    let weight =
        |distance: f32| arm_with(Vec3::Z * distance, Vec3::Y, HAND_LENGTH).weight(&SHIPPED);

    assert_eq!(weight(0.16), 1.0);
    assert_eq!(weight(0.30), 1.0);
    assert!((weight(0.13) - 0.5).abs() <= 1e-4, "{}", weight(0.13));
    assert_eq!(weight(0.10), 0.0);
    assert_eq!(weight(0.0), 0.0);
}

#[test]
fn a_hold_point_from_1_mm_to_10_cm_from_the_wrist_acts_and_any_other_does_not() {
    let weight = |length: f32| arm_with(Vec3::Z * 0.3, Vec3::Y, length).weight(&SHIPPED);

    assert_eq!(weight(SHIPPED.hold_least), 1.0, "exactly 1 mm");
    assert_eq!(weight(SHIPPED.hold_most), 1.0, "exactly 10 cm");
    assert_eq!(weight(0.0009), 0.0, "0.9 mm");
    assert_eq!(weight(0.101), 0.0, "10.1 cm");
    assert_eq!(weight(0.0), 0.0, "on the wrist");
    assert_eq!(SHIPPED.hold_least, 0.001);
    assert_eq!(SHIPPED.hold_most, 0.10);
}

/// The angle, in degrees, between the forearm and the hand `turn` puts `arm`'s hand in.
fn bend_after(arm: &ArmPoints, turn: Quat) -> f32 {
    let hand = turn * arm.hand;
    arm.forearm(hand).angle_between(hand).to_degrees()
}

#[test]
fn a_grip_at_the_shoulder_or_a_hand_along_the_forearm_bends_finitely_and_within_the_limit() {
    // Weights forced to 1 everywhere, so the passes run whatever the distance.
    let open = crate::tuning::WristBend {
        gone_at: -1.0,
        full_from: -0.5,
        ..SHIPPED
    };
    let straight_ahead = Vec3::Z * 0.72;
    let cases = [
        (
            "the grip on the shoulder",
            arm_with(Vec3::ZERO, Vec3::Z, HAND_LENGTH),
        ),
        (
            "the wrist on the shoulder",
            arm_with(Vec3::Y * HAND_LENGTH, Vec3::Y, HAND_LENGTH),
        ),
        (
            "the hand along the forearm",
            arm_with(straight_ahead, Vec3::Z, HAND_LENGTH),
        ),
        (
            "the hand against the forearm",
            arm_with(straight_ahead, Vec3::NEG_Z, HAND_LENGTH),
        ),
        (
            "the hand across a bent forearm",
            arm_with(Vec3::new(0.0, -0.1, 0.3), Vec3::Y, HAND_LENGTH),
        ),
    ];

    for (what, arm) in cases {
        let turn = wrist_bend::wrist_bend(&arm, &open);

        assert!(turn.is_finite() && turn.is_normalized(), "{what}: {turn:?}");
        let bend = bend_after(&arm, turn);
        assert!(bend.is_finite(), "{what}: the bend is {bend}");
        let natural = bend_after(&arm, Quat::IDENTITY);
        assert!(
            bend <= LIMIT_DEGREES.max(natural),
            "{what}: the bend went from {natural} to {bend} degrees"
        );
        // A grip on the shoulder is where no arm can meet the limit, which is why the rule fades
        // out there: it may not make the bend worse, and with the shipped fade it does not act.
        if what == "the grip on the shoulder" {
            let shipped = wrist_bend::wrist_bend(&arm, &SHIPPED);
            assert_eq!(
                shipped,
                Quat::IDENTITY,
                "{what}: the shipped fade still turns it"
            );
        } else {
            assert!(bend <= LIMIT_DEGREES, "{what}: the bend is {bend} degrees");
        }
    }
}

#[test]
fn looking_level_a_wrist_keeps_about_a_third_of_the_bend_the_clips_give_it() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    for (name, stand) in [
        ("standing", Stand::Standing),
        ("crouched", Stand::Crouched),
        ("prone", Stand::Prone),
    ] {
        for &anchor in anchors(stand) {
            let setup = Setup {
                stand,
                anchor,
                blend: 0.0,
            };

            let (on, off) = draw_both(&full, &held, setup, 0.0);

            for (side, (with, without)) in ["left", "right"]
                .into_iter()
                .zip(bends(&full, &on).into_iter().zip(bends(&full, &off)))
            {
                assert!(
                    without >= 15.0,
                    "{name}, {anchor:?}: the {side} wrist bends only {without} degrees without \
                     the rule, so the case tests nothing"
                );
                assert!(
                    with >= 5.0 && (0.2..=0.6).contains(&(with / without)),
                    "{name}, {anchor:?}: the {side} wrist bends {with} degrees, {without} \
                     without the rule"
                );
            }
        }
    }
}

#[test]
fn the_wrist_keeps_a_third_of_the_angle_below_the_limit_and_the_limit_above_it() {
    let (mut below, mut above) = (0, 0);

    for degrees in (0..=150).step_by(10) {
        let turned = Quat::from_rotation_x((degrees as f32).to_radians());
        let arm = arm_with(Vec3::new(0.0, -0.15, 0.35), turned * Vec3::Z, HAND_LENGTH);
        let natural = bend_after(&arm, Quat::IDENTITY);
        let want = (natural * SHIPPED.share).min(SHIPPED.limit_degrees);
        if natural < 6.0 {
            continue;
        }

        let kept = bend_after(&arm, wrist_bend::wrist_bend(&arm, &SHIPPED));

        assert!(
            (kept - want).abs() <= 1.5,
            "a natural bend of {natural} degrees keeps {kept}, expected {want}"
        );
        if natural * SHIPPED.share < SHIPPED.limit_degrees {
            below += 1;
        } else {
            above += 1;
        }
    }

    assert!(below >= 2 && above >= 2, "below {below}, above {above}");
}

#[test]
fn low_stance_check_names_a_wrist_bent_past_the_limit_and_passes_it_with_the_rule() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);
    let setup = Setup {
        stand: Stand::Crouched,
        anchor: Anchor::View,
        blend: 0.0,
    };
    let pose_at = |pitch: i32| {
        let nodes = draw(&full, &held, setup, pitch as f32);
        FramePose::from_nodes(Affine3A::IDENTITY, nodes)
    };
    let seen = ("crouched", "full body");

    let with = check_low_wrists(seen, &full, &pose_at);
    let without = wrist_bend::without(|| check_low_wrists(seen, &full, &pose_at));

    assert_eq!(with, Ok(()));
    let Err(LowStanceFault::WristBent {
        stance,
        body,
        pitch,
        hand,
        degrees,
    }) = without
    else {
        panic!("expected a bent wrist without the rule, got {without:?}");
    };
    assert_eq!((stance, body), seen);
    assert!((-45..=45).contains(&pitch), "{pitch}");
    assert!(["left", "right"].contains(&hand), "{hand}");
    assert!(degrees > LIMIT_DEGREES, "{degrees}");
    assert!(without_message(&full, &pose_at).contains("wrist bends"));
}

/// The message of the fault the unbent body draws.
fn without_message(full: &Model, pose_at: &impl Fn(i32) -> FramePose) -> String {
    wrist_bend::without(|| check_low_wrists(("crouched", "full body"), full, pose_at))
        .expect_err("the unbent body bends a wrist")
        .to_string()
}

#[test]
fn low_stance_check_leaves_a_hand_whose_hold_point_is_not_at_hand_length_alone() {
    let full = load(BODY);
    let held = animator(&full);
    let setup = Setup {
        stand: Stand::Crouched,
        anchor: Anchor::View,
        blend: 0.0,
    };
    let pose_at = |pitch: i32| {
        let nodes = draw(&full, &held, setup, pitch as f32);
        FramePose::from_nodes(Affine3A::IDENTITY, nodes)
    };

    let result =
        wrist_bend::without(|| check_low_wrists(("crouched", "full body"), &full, &pose_at));

    assert_eq!(result, Ok(()));
}

#[test]
fn a_hand_already_along_its_forearm_is_not_turned() {
    let arm = arm_with(Vec3::Z * 0.72, Vec3::Z, HAND_LENGTH);

    let turn = wrist_bend::wrist_bend(&arm, &SHIPPED);

    assert!(
        turn.angle_between(Quat::IDENTITY) <= 1e-5,
        "the hand was turned {turn:?}"
    );
}

#[test]
fn drawing_the_same_pose_twice_gives_the_same_nodes() {
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);

    for (name, stand, blend) in BODIES {
        for &anchor in anchors(stand) {
            let setup = Setup {
                stand,
                anchor,
                blend,
            };
            for (lean_name, lean) in leans() {
                let first = draw_leaning(&full, &held, setup, -30.0, lean);
                let second = draw_leaning(&full, &held, setup, -30.0, lean);

                let bits = |nodes: &[Affine3A]| -> Vec<[u32; 12]> {
                    nodes
                        .iter()
                        .map(|node| node.to_cols_array().map(f32::to_bits))
                        .collect()
                };
                assert_eq!(
                    bits(&first),
                    bits(&second),
                    "{name}, {anchor:?}, {lean_name}"
                );
            }
        }
    }
}

#[test]
fn the_rifle_is_where_it_was_in_the_worst_pose_to_a_tenth_of_a_millimetre() {
    let held = held_models_at_hand_length();
    let full = &*held.full_body;
    let idle = animator(full);
    let lean = Lean::full(LeanSide::Left);

    for anchor in [Anchor::View, Anchor::Shoulder] {
        let setup = Setup {
            stand: Stand::Standing,
            anchor,
            blend: 1.0,
        };
        let on = draw_leaning(full, &idle, setup, -45.0, lean);
        let off = wrist_bend::without(|| draw_leaning(full, &idle, setup, -45.0, lean));

        let rifle = |nodes: &[Affine3A]| {
            let pose = FramePose::from_nodes(Affine3A::IDENTITY, nodes.to_vec());
            rifle_transform(full, &pose, &held.rifle).expect("the rifle has grip_r")
        };
        let (with, without) = (rifle(&on), rifle(&off));

        assert!(
            turns(full, &on)[1] >= 2.0,
            "{anchor:?}: the rule did not turn the hand, so the case tests nothing"
        );
        assert!(
            with.abs_diff_eq(without, 1e-4),
            "{anchor:?}: the rifle is at {with:?}, it was at {without:?}"
        );
    }
}

#[test]
fn a_hold_point_far_from_the_wrist_is_left_alone() {
    let setup = Setup {
        stand: Stand::Standing,
        anchor: Anchor::Shoulder,
        blend: 0.0,
    };
    // Each body, the lengths of its left and right hold point from the wrist, and whether the rule
    // acts on that hand.
    let bodies = [
        ("the placeholder", None, [false; 2]),
        ("both at 12 cm", Some([0.12, 0.12]), [false; 2]),
        ("both at 10.1 cm", Some([0.101, 0.101]), [false; 2]),
        (
            "both under a millimetre",
            Some([0.0005, 0.0005]),
            [false; 2],
        ),
        ("both at 9.9 cm", Some([0.099, 0.099]), [true; 2]),
        (
            "the right far, the left at 7 cm",
            Some([0.07, 0.12]),
            [true, false],
        ),
        (
            "the left far, the right at 7 cm",
            Some([0.12, 0.07]),
            [false, true],
        ),
    ];

    for (name, lengths, acts) in bodies {
        let full = lengths.map_or_else(|| load(BODY), |lengths| model_with_holds_at(BODY, lengths));
        let held = animator(&full);
        let mut most_turn = [0.0_f32; 2];
        let mut differs = false;

        for degrees in pitches() {
            let (on, off) = draw_both(&full, &held, setup, degrees);

            let turned = turns(&full, &on);
            most_turn = [most_turn[0].max(turned[0]), most_turn[1].max(turned[1])];
            differs |= on
                .iter()
                .zip(&off)
                .any(|(with, without)| !with.abs_diff_eq(*without, 1e-4));
        }

        for (side, (turn, acts)) in ["left", "right"]
            .into_iter()
            .zip(most_turn.into_iter().zip(acts))
        {
            if acts {
                assert!(
                    turn >= 2.0,
                    "{name}: the rule left the {side} hand alone ({turn} degrees)"
                );
            } else {
                assert!(
                    turn <= NO_TURN_DEGREES,
                    "{name}: the rule turned the {side} hand {turn} degrees"
                );
            }
        }
        assert_eq!(
            differs,
            acts.into_iter().any(|acts| acts),
            "{name}: the drawn body differs from the one drawn without the rule"
        );
    }
}

/// A fist with every joint curled, so a hold point on a finger bone is carried by the fist pass.
fn curled_fist() -> Fist {
    Fist::new([40.0, 50.0, 30.0], [20.0; 3], Vec3::X, Vec::new()).expect("a valid fist")
}

/// `model` looking `degrees` up with its rifle shouldered, hung from `anchor`, the fist laid.
fn draw_fisted(
    model: &Model,
    animator: &Animator,
    anchor: Anchor,
    degrees: f32,
    fist: &Fist,
) -> Vec<Affine3A> {
    let hang = Hang {
        pose: &HeldPose::SHOULDERED,
        anchor,
        raised: 1.0,
        work: None,
    };
    drawn_nodes_anchored(
        model,
        animator,
        &looking(degrees, Lean::default()),
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        Some(fist),
        hang,
    )
}

#[test]
fn a_hold_point_on_a_finger_is_left_alone_with_a_fist_laid() {
    let fist = curled_fist();
    let control = body_with_holds_at_hand_length(BODY);
    let control_animator = animator(&control);
    let sides = [
        ("left", [true, false]),
        ("right", [false, true]),
        ("both", [true, true]),
    ];

    for anchor in [Anchor::View, Anchor::Shoulder] {
        let mut acted = [false; 2];
        for degrees in pitches() {
            let on = draw_fisted(&control, &control_animator, anchor, degrees, &fist);
            let off = wrist_bend::without(|| {
                draw_fisted(&control, &control_animator, anchor, degrees, &fist)
            });
            for (acted, hand) in acted.iter_mut().zip([Bone::HandL, Bone::HandR]) {
                let at = bone(&control, hand);
                *acted |= moved(on[at], off[at]);
            }
        }
        assert_eq!(
            acted, [true; 2],
            "{anchor:?}: the rule turns no hand of the body with its holds on the hands, so the \
             case tests nothing"
        );
    }

    for (name, on_finger) in sides {
        let full = body_with_holds_on_fingers(BODY, on_finger);
        let held = animator(&full);
        for anchor in [Anchor::View, Anchor::Shoulder] {
            let mut still_acts = [false; 2];
            for degrees in pitches() {
                let on = draw_fisted(&full, &held, anchor, degrees, &fist);
                let off = wrist_bend::without(|| draw_fisted(&full, &held, anchor, degrees, &fist));

                for (side, grip) in [("left", LEFT_HAND), ("right", RIFLE_HAND)] {
                    let hold = hold_index(&full, grip);
                    assert!(
                        on[hold].abs_diff_eq(off[hold], 1e-3),
                        "{name} on a finger, {anchor:?}, looking {degrees} degrees up: the {side} \
                         hold node is at {:?}, it was at {:?}",
                        on[hold],
                        off[hold]
                    );
                }
                for (index, hand) in [Bone::HandL, Bone::HandR].into_iter().enumerate() {
                    let at = bone(&full, hand);
                    if !on_finger[index] {
                        still_acts[index] |= moved(on[at], off[at]);
                    }
                }
                let pose_on = FramePose::from_nodes(Affine3A::IDENTITY, on);
                let pose_off = FramePose::from_nodes(Affine3A::IDENTITY, off);
                let rifle = load(RIFLE);
                let (drawn_at, was) = (
                    rifle_transform(&full, &pose_on, &rifle).expect("the rifle has grip_r"),
                    rifle_transform(&full, &pose_off, &rifle).expect("the rifle has grip_r"),
                );
                assert!(
                    drawn_at.abs_diff_eq(was, 1e-3),
                    "{name} on a finger, {anchor:?}, looking {degrees} degrees up: the rifle is \
                     drawn at {drawn_at:?}, it was at {was:?}"
                );
            }
            for (index, side) in ["left", "right"].into_iter().enumerate() {
                assert!(
                    on_finger[index] || still_acts[index],
                    "{name} on a finger, {anchor:?}: the rule no longer turns the {side} hand, \
                     whose hold point is on the hand"
                );
            }
        }
    }
}

#[test]
fn low_stance_check_leaves_a_hand_whose_hold_point_hangs_from_a_finger_alone() {
    let setup = Setup {
        stand: Stand::Crouched,
        anchor: Anchor::View,
        blend: 0.0,
    };
    let check = |model: &Model| {
        let held = animator(model);
        let pose_at = |pitch: i32| {
            let nodes = draw(model, &held, setup, pitch as f32);
            FramePose::from_nodes(Affine3A::IDENTITY, nodes)
        };
        wrist_bend::without(|| check_low_wrists(("crouched", "full body"), model, &pose_at))
    };

    let control = check(&body_with_holds_at_hand_length(BODY));
    let both = check(&body_with_holds_on_fingers(BODY, [true; 2]));
    let left = check(&body_with_holds_on_fingers(BODY, [true, false]));
    let right = check(&body_with_holds_on_fingers(BODY, [false, true]));

    assert!(
        matches!(control, Err(LowStanceFault::WristBent { .. })),
        "the body with its holds on the hands is not refused, so the case tests nothing: {control:?}"
    );
    assert_eq!(both, Ok(()));
    assert!(
        matches!(left, Err(LowStanceFault::WristBent { hand: "right", .. })),
        "the left hold point is on a finger and the right on the hand: expected the right wrist \
         refused and not the left: {left:?}"
    );
    assert!(
        matches!(right, Err(LowStanceFault::WristBent { hand: "left", .. })),
        "the right hold point is on a finger and the left on the hand: expected the left wrist \
         refused and not the right: {right:?}"
    );
}

// The elbow's side.

/// The elbow of an arm on `side`, from a shoulder at `(side * 0.2, 0, 0)`, with its wrist at `wrist`
/// as the body's `rest` closes it. The bones are 0.28 and 0.27 m.
fn elbow_of(rest: crate::tuning::ElbowRest, side: f32, wrist: Vec3) -> Vec3 {
    let (upper, fore) = (0.28, 0.27);
    let shoulder = Vec3::new(side * 0.2, 0.0, 0.0);
    let chord = wrist - shoulder;
    let along = chord.normalize();
    let dist = chord.length();
    let reach = (upper * upper - fore * fore + dist * dist) / (2.0 * dist);
    let radius = (upper * upper - reach * reach).max(0.0).sqrt();
    let direction =
        super::elbow_rest::elbow_rest_of(rest, side, (shoulder, wrist), (upper, fore), None);
    let side_of = (direction - along * direction.dot(along)).normalize();
    shoulder + along * reach + side_of * radius
}

#[test]
fn a_carried_elbow_keeps_its_side_as_the_hand_passes_the_rest_direction() {
    let shoulder_of = |side: f32| Vec3::new(side * 0.2, 0.0, 0.0);
    let mut biggest_ratio = 0.0_f32;
    let mut steps = 0;

    for rest in [
        crate::tuning::SHIPPED_ELBOW_REST,
        crate::tuning::SHIPPED_CROUCHED_ELBOW_REST,
    ] {
        for side in [1.0_f32, -1.0] {
            let along_rest = rest.direction(side).normalize();
            // Two great circles through the rest direction, the wrist crossing it in 0.25 degree steps.
            for across in [Vec3::X, Vec3::Z] {
                let across = (across - along_rest * across.dot(along_rest)).normalize();
                let wrist_at = |degrees: f32| {
                    let angle = degrees.to_radians();
                    let along = along_rest * angle.cos() + across * angle.sin();
                    shoulder_of(side) + along * 0.4
                };
                let mut previous = (wrist_at(-40.0), elbow_of(rest, side, wrist_at(-40.0)));
                for step in -159..=160 {
                    let wrist = wrist_at(step as f32 * 0.25);
                    let elbow = elbow_of(rest, side, wrist);
                    let moved = elbow.distance(previous.1);
                    let wrist_moved = wrist.distance(previous.0);
                    assert!(
                        moved <= 4.0 * wrist_moved + 1e-4,
                        "{rest:?}, side {side}: the wrist moved {wrist_moved} m and the elbow {moved} m at \
                         {} degrees from the rest direction",
                        step as f32 * 0.25
                    );
                    biggest_ratio = biggest_ratio.max(moved / wrist_moved);
                    previous = (wrist, elbow);
                    steps += 1;
                }
            }
        }
    }

    assert!(
        steps > 2000 && biggest_ratio > 0.1,
        "the sweep tested nothing"
    );
}

/// The most, in metres, an elbow may move in one tick of a reload.
const ELBOW_TICK: f32 = 0.11;

#[test]
fn no_elbow_jumps_through_a_reload() {
    let full = body_with_holds_at_hand_length(BODY);
    let elbows = [Bone::LowerArmL, Bone::LowerArmR].map(|bone_of| bone(&full, bone_of));
    let mut compared = 0;

    for stand in [Stand::Standing, Stand::Crouched, Stand::Prone] {
        for (lean_name, lean) in leans() {
            for clip in [
                reload_clip(Stage::Remove),
                reload_clip(Stage::Seat),
                reload_clip(Stage::Charge),
                "rifle_check",
            ] {
                for degrees in (-5..=5).map(|step| step as f32 * 15.0) {
                    let setup = Setup {
                        stand,
                        anchor: Anchor::View,
                        blend: 0.0,
                    };
                    let mut previous: Option<[Vec3; 2]> = None;
                    for tick in 0..STAGE_TICKS {
                        let animator = reloading_at(&full, clip, tick);
                        let nodes = draw_leaning(&full, &animator, setup, degrees, lean);
                        let now = elbows.map(|elbow| place(&nodes, elbow));
                        if let Some(before) = previous {
                            for (which, (a, b)) in before.into_iter().zip(now).enumerate() {
                                assert!(
                                    a.distance(b) <= ELBOW_TICK,
                                    "{stand:?}, {lean_name}, {clip}, looking {degrees} degrees up: the \
                                     elbow {which} moved {} m at tick {tick}",
                                    a.distance(b)
                                );
                                compared += 1;
                            }
                        }
                        previous = Some(now);
                    }
                }
            }
        }
    }

    assert!(compared > 10_000, "compared {compared} elbow steps");
}

#[test]
fn a_stance_change_that_draws_the_prone_body_does_not_carry_the_side() {
    use crate::tuning::{
        SHIPPED_CROUCHED_ELBOW_REST, SHIPPED_ELBOW_REST, SHIPPED_PRONE_ELBOW_REST,
    };

    for (from, to) in [
        (SHIPPED_ELBOW_REST, SHIPPED_PRONE_ELBOW_REST),
        (SHIPPED_PRONE_ELBOW_REST, SHIPPED_ELBOW_REST),
        (SHIPPED_CROUCHED_ELBOW_REST, SHIPPED_PRONE_ELBOW_REST),
        (SHIPPED_PRONE_ELBOW_REST, SHIPPED_CROUCHED_ELBOW_REST),
    ] {
        for fraction in [0.0, 0.01, 0.5, 0.99, 1.0] {
            let blended = from.lerp(to, fraction);
            assert!(
                !blended.carries_side && blended.carried_from(1.0).is_none(),
                "{fraction} of the way from {from:?} to {to:?} carries the side"
            );
        }
    }
    assert!(
        SHIPPED_ELBOW_REST
            .lerp(SHIPPED_CROUCHED_ELBOW_REST, 0.5)
            .carries_side
    );

    // Drawn: a body a tenth of the way from standing to prone closes its elbows as today's rule does.
    let full = body_with_holds_at_hand_length(BODY);
    let held = animator(&full);
    let stance = low_stance_for(Posture::Prone).expect("a prone body has a stance");
    let low = low_animator(&full, stance);
    let standing = LowPlace {
        elbow_rest: SHIPPED_ELBOW_REST,
        ..LowPlace::at(stance, 0.0)
    };
    let place = standing.lerp(LowPlace::at(stance, 1.0), 0.1);
    assert!(!place.elbow_rest.carries_side);
    let drawn = looking(0.0, Lean::default());
    let pose = HeldPose::SHOULDERED;
    let hang = Hang {
        pose: &pose,
        anchor: Anchor::View,
        raised: 1.0,
        work: None,
    };
    let body = LowBody {
        animator: &low,
        place,
    };
    let nodes = drawn_nodes_low_anchored_on(
        &full,
        &held,
        &body,
        &drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        (None, hang, &Ground::NONE),
    );
    let at = |which| place_of(&nodes, bone(&full, which));
    let pelvis = at(Bone::Pelvis);
    for (upper, lower, hand) in [
        (Bone::UpperArmL, Bone::LowerArmL, Bone::HandL),
        (Bone::UpperArmR, Bone::LowerArmR, Bone::HandR),
    ] {
        let (shoulder, elbow, wrist) = (at(upper), at(lower), at(hand));
        let side = (shoulder.x - pelvis.x).signum();
        let along = (wrist - shoulder).normalize();
        let square = |v: Vec3| v - along * v.dot(along);
        let offset = square(elbow - shoulder);
        let plain = square(place.elbow_rest.direction(side));
        let carried = {
            let from = SHIPPED_ELBOW_REST.carried_from(side).expect("it carries");
            let dir = place.elbow_rest.direction(side);
            Quat::from_rotation_arc(from, along) * (dir - from * dir.dot(from))
        };
        assert!(
            plain.angle_between(carried).to_degrees() > 5.0,
            "the carried and the plain limit are alike here, so the case tests nothing"
        );
        assert!(
            offset.angle_between(plain).to_degrees() <= 3.0,
            "the elbow of the {upper:?} arm is {} degrees from today's limit",
            offset.angle_between(plain).to_degrees()
        );
    }
}

fn place_of(nodes: &[Affine3A], index: usize) -> Vec3 {
    place(nodes, index)
}

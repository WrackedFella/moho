//! A body seen from outside hangs the rifle from its right shoulder: the stock follows every step,
//! the chest is steady while the rifle is raised, and the hands stay on the rifle. First person
//! hangs it from the view.
//!
//! The placeholder's own clips leave the chest square, so these run on a body whose gait clips
//! twist `spine_01` by 30 degrees to each side.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use super::test_fixtures::{animator, load, node, rifle};
use super::*;
use crate::held_pose::HeldPoseEase;
use crate::test_support::model_with_chest_twist;
use crate::tuning::SHIPPED_LOW_STANCE;
use crate::tuning::{SHIPPED_CARRY, SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_READY};

/// The gait clips of the placeholder body, slowest first.
const GAIT_CLIPS: [&str; 4] = ["rifle_walk", "rifle_jog_slow", "rifle_jog", "rifle_run"];

/// How far, in degrees, the test body's gait clips twist the chest to each side.
const TWIST_DEGREES: f32 = 30.0;

/// How far, in metres, the stock may be from its place in the shoulder.
const STOCK_REACH: f32 = 0.02;

/// How far, in degrees, a chest or head may be from where the rule puts it.
const ANGLE_TOLERANCE: f32 = 0.5;

/// The pitches, in degrees, the hands must stay on the rifle at.
const PITCHES: [f32; 3] = [-45.0, 0.0, 45.0];

/// A point at the rifle's butt, in the rifle's own frame: 35 cm behind the grip, down the bore.
const STOCK: Vec3 = Vec3::new(0.0, 0.0, -0.35);

/// Ticks a reload stage runs for in these tests, and the ticks of it that are looked at.
const STAGE_TICKS: u32 = 48;
const SEEN_TICKS: [u32; 5] = [0, 12, 24, 36, 47];

fn tick_seconds() -> f32 {
    1.0 / crate::TICK_HZ as f32
}

/// The full body with its chest twisting in every gait clip.
fn twisted() -> &'static Model {
    static TWISTED: OnceLock<Model> = OnceLock::new();
    TWISTED.get_or_init(|| model_with_chest_twist(crate::body::BODY, &GAIT_CLIPS, TWIST_DEGREES))
}

fn tuning() -> (&'static HeldBodyTuning, &'static LeanTuning) {
    (&SHIPPED_HELD_BODY, &SHIPPED_LEAN)
}

/// A standing view, turned and off the origin, `pitch_degrees` up.
fn standing_view(pitch_degrees: f32) -> Drawn {
    Drawn {
        yaw: 0.5,
        pitch: pitch_degrees.to_radians(),
        eye: Vec3::new(1.0, 1.63, 2.0),
        feet: Vec3::new(1.0, 0.0, 2.0),
        lean: Lean::default(),
        hold: VerticalHold::Floor,
    }
}

/// A crouched view, turned and off the origin, `pitch_degrees` up.
fn crouched_view(pitch_degrees: f32) -> Drawn {
    Drawn {
        eye: Vec3::new(1.0, 1.05, 2.0),
        hold: VerticalHold::Eye { lift: 0.0 },
        ..standing_view(pitch_degrees)
    }
}

/// `model` playing `clip` from its start.
fn gait(model: &Model, clip: &str) -> Animator {
    let mut animator = animator(model);
    animator
        .base_mut()
        .play(model, clip, Playback::Loop)
        .expect("the body has the gait clip");
    animator
}

/// The animator of `clip` at each tick of one loop of it.
fn strides(model: &Model, clip: &str) -> Vec<Animator> {
    let mut playing = gait(model, clip);
    let duration = model.clips()[model.clip(clip).expect("the body has the clip")].duration();
    let ticks = (duration * crate::TICK_HZ as f32).round() as usize;
    (0..ticks)
        .map(|_| {
            let at = playing.clone();
            playing.advance(model, tick_seconds());
            at
        })
        .collect()
}

fn hung(
    model: &Model,
    source: &Animator,
    drawn: &Drawn,
    pose: &HeldPose,
    hang: (Anchor, f32),
) -> Vec<Affine3A> {
    let (anchor, raised) = hang;
    let hang = Hang {
        pose,
        anchor,
        raised,
        work: None,
    };
    drawn_nodes_anchored(model, source, drawn, tuning(), None, hang)
}

fn hung_low(
    model: &Model,
    source: &Animator,
    drawn: &Drawn,
    pose: &HeldPose,
    hang: (Anchor, f32),
) -> Vec<Affine3A> {
    let still = low_animator(model, &SHIPPED_LOW_STANCE);
    let low = LowBody {
        animator: &still,
        place: LowPlace::at(&SHIPPED_LOW_STANCE, 1.0),
    };
    let (anchor, raised) = hang;
    let hang = Hang {
        pose,
        anchor,
        raised,
        work: None,
    };
    drawn_nodes_low_anchored(model, source, &low, drawn, tuning(), None, hang)
}

/// A body seen from outside, standing or crouched, moving in one gait clip.
#[derive(Clone, Copy, Debug)]
struct Case {
    who: &'static str,
    clip: &'static str,
    crouched: bool,
}

/// Who is seen at which pace with the rifle raised: the six rows of the scenario. The player's
/// rifle is lowered in a sprint in play, which `both_hands_stay_on_a_lowered_rifle_in_every_gait`
/// covers.
const CASES: [Case; 6] = [
    Case {
        who: "an enemy walking",
        clip: "rifle_walk",
        crouched: false,
    },
    Case {
        who: "an enemy running",
        clip: "rifle_run",
        crouched: false,
    },
    Case {
        who: "the observer walking",
        clip: "rifle_walk",
        crouched: false,
    },
    Case {
        who: "the observer jogging",
        clip: "rifle_jog",
        crouched: false,
    },
    Case {
        who: "the observer sprinting",
        clip: "rifle_run",
        crouched: false,
    },
    Case {
        who: "the observer crouched",
        clip: "rifle_walk",
        crouched: true,
    },
];

impl Case {
    /// The body drawn `pitch_degrees` up, the rifle hung from the shoulder, with `source` playing
    /// the clip.
    fn nodes(
        &self,
        source: &Animator,
        pitch_degrees: f32,
        pose: &HeldPose,
        raised: f32,
    ) -> Vec<Affine3A> {
        let hang = (Anchor::Shoulder, raised);
        if self.crouched {
            hung_low(twisted(), source, &crouched_view(pitch_degrees), pose, hang)
        } else {
            hung(twisted(), source, &standing_view(pitch_degrees), pose, hang)
        }
    }

    /// The body as first person's rule draws it standing still at a level view: where the stock
    /// and hand sit from the shoulder before any stride.
    fn still(&self) -> Vec<Affine3A> {
        let model = twisted();
        let idle = animator(model);
        if self.crouched {
            let low_pose = low_animator(model, &SHIPPED_LOW_STANCE);
            let low = LowBody {
                animator: &low_pose,
                place: LowPlace::at(&SHIPPED_LOW_STANCE, 1.0),
            };
            drawn_nodes_low(
                model,
                &idle,
                &low,
                &crouched_view(0.0),
                tuning(),
                None,
                &HeldPose::SHOULDERED,
            )
        } else {
            drawn_nodes_held(
                model,
                &idle,
                &standing_view(0.0),
                tuning(),
                None,
                &HeldPose::SHOULDERED,
            )
        }
    }
}

fn point(nodes: &[Affine3A], name: &str) -> Vec3 {
    nodes[node(twisted(), name)].translation.into()
}

/// Where the rifle is placed on the body of `nodes`.
fn rifle_at(nodes: &[Affine3A], rifle: &Model) -> Affine3A {
    let pose = FramePose::from_nodes(Affine3A::IDENTITY, nodes.to_vec());
    rifle_transform(twisted(), &pose, rifle).expect("the rifle has grip_r")
}

/// The rifle's point `name` on the body of `nodes`.
fn rifle_point(nodes: &[Affine3A], rifle: &Model, name: &str) -> Vec3 {
    let at = point_of(rifle, name);
    rifle_at(nodes, rifle).transform_point3(at)
}

fn point_of(rifle: &Model, name: &str) -> Vec3 {
    rifle
        .node(name)
        .unwrap_or_else(|| panic!("the rifle has {name}"))
        .rest
        .translation
        .into()
}

/// How far the butt of the rifle is from the right shoulder.
fn stock_from_shoulder(nodes: &[Affine3A], rifle: &Model) -> Vec3 {
    rifle_at(nodes, rifle).transform_point3(STOCK) - point(nodes, "upperarm_r")
}

/// How far the right hand's hold is from the right shoulder.
fn hand_from_shoulder(nodes: &[Affine3A]) -> Vec3 {
    point(nodes, "hold_r") - point(nodes, "upperarm_r")
}

/// The twist about the vertical of `at`, in radians.
fn twist_of(at: Affine3A) -> f32 {
    let turn = Quat::from_mat3a(&at.matrix3);
    let turn = if turn.w < 0.0 { -turn } else { turn };
    2.0 * turn.y.atan2(turn.w)
}

/// The chest of `model`: the last bone of its aim chain, the one the rule steadies. The
/// placeholder has the one spine bone, `spine_01`.
fn chest_node(model: &Model) -> usize {
    aim_chain(model)
        .iter()
        .map(|link| link.node)
        .max()
        .expect("the body has spine bones")
}

fn chest_in(model: &Model, nodes: &[Affine3A]) -> f32 {
    twist_of(nodes[chest_node(model)])
}

fn chest_of(nodes: &[Affine3A]) -> f32 {
    chest_in(twisted(), nodes)
}

/// The chest's twist in the clip `source` plays, with no aim on it.
fn clip_chest(source: &Animator) -> f32 {
    chest_of(source.pose(twisted()).nodes())
}

/// The direction, as a heading about the vertical, `at` faces along +Z.
fn heading_of(at: Affine3A) -> f32 {
    let forward = at.transform_vector3(Vec3::Z);
    forward.x.atan2(forward.z)
}

/// The angle in degrees between two headings.
fn degrees_apart(a: f32, b: f32) -> f32 {
    ((a - b + PI).rem_euclid(TAU) - PI).to_degrees().abs()
}

#[track_caller]
fn assert_chest(got: f32, want: f32, what: &str) {
    assert!(
        degrees_apart(got, want) <= ANGLE_TOLERANCE,
        "{what}: the chest is turned {} degrees, expected {}",
        got.to_degrees(),
        want.to_degrees()
    );
}

#[test]
fn the_stock_stays_in_the_shoulder_through_every_stride() {
    let rifle = rifle();
    for case in CASES {
        let still = case.still();
        let place = stock_from_shoulder(&still, &rifle);

        for (tick, source) in strides(twisted(), case.clip).iter().enumerate() {
            let nodes = case.nodes(source, 0.0, &HeldPose::SHOULDERED, 1.0);

            let stock = stock_from_shoulder(&nodes, &rifle);
            assert!(
                stock.distance(place) <= STOCK_REACH,
                "{} at tick {tick}: the stock is {} m from its place in the shoulder",
                case.who,
                stock.distance(place)
            );
        }
    }
}

#[test]
fn both_hands_stay_on_the_rifle_through_every_stride() {
    let rifle = rifle();
    for case in CASES {
        let still = case.still();
        let hold = hand_from_shoulder(&still);

        for (tick, source) in strides(twisted(), case.clip).iter().enumerate() {
            for pitch in PITCHES {
                let nodes = case.nodes(source, pitch, &HeldPose::SHOULDERED, 1.0);

                let what = format!("{} at tick {tick}, aiming {pitch} degrees up", case.who);
                let right = hand_from_shoulder(&nodes);
                let right_place = Quat::from_rotation_x(-pitch.to_radians()) * hold;
                assert!(
                    right.distance(right_place) <= GRIP_TOLERANCE,
                    "{what}: the right hand is {} m from the rifle's place in the shoulder",
                    right.distance(right_place)
                );
                let left = point(&nodes, LEFT_HAND.hold);
                let handguard = rifle_point(&nodes, &rifle, LEFT_HAND.grip);
                assert!(
                    left.distance(handguard) <= GRIP_TOLERANCE,
                    "{what}: the left hand is {} m off the handguard",
                    left.distance(handguard)
                );
            }
        }
    }
}

#[test]
fn a_raised_rifle_leaves_the_chest_a_tenth_of_the_clips_swing() {
    let model = twisted();
    for clip in GAIT_CLIPS {
        let mut widest = 0.0_f32;
        for (tick, source) in strides(model, clip).iter().enumerate() {
            let swing = clip_chest(source);
            widest = widest.max(swing.abs());

            let nodes = hung(
                model,
                source,
                &standing_view(0.0),
                &HeldPose::SHOULDERED,
                (Anchor::Shoulder, 1.0),
            );

            assert_chest(
                chest_of(&nodes),
                0.1 * swing,
                &format!("{clip} at tick {tick}"),
            );
        }
        assert!(
            widest.to_degrees() > 25.0,
            "{clip}: the test body's chest swings only {} degrees",
            widest.to_degrees()
        );
    }
}

#[test]
fn the_legs_are_posed_as_the_clip_has_them() {
    let model = twisted();
    let spine = bone(model, Bone::Spine);
    for clip in GAIT_CLIPS {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            for raised in [1.0, 0.0] {
                let drawn = standing_view(20.0);
                let mut pitched = source.clone();
                pitched.set_aim_pitch(body_pitch(drawn.pitch, &SHIPPED_HELD_BODY));
                let clip_pose = pitched.pose(model);

                let nodes = hung(
                    model,
                    source,
                    &drawn,
                    &HeldPose::SHOULDERED,
                    (Anchor::Shoulder, raised),
                );

                for (index, (got, want)) in nodes.iter().zip(clip_pose.nodes()).enumerate() {
                    if !is_under(model, index, spine) {
                        assert!(
                            got.abs_diff_eq(*want, 1e-4),
                            "{clip} at tick {tick}, raised {raised}: node {index} is {got:?}, the \
                             clip has {want:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn lowering_the_rifle_mid_jog_returns_the_swing_without_a_jump() {
    let model = twisted();
    let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);
    let mut source = gait(model, "rifle_jog");
    let lowering_from = 20;
    let mut last: Option<(f32, f32, f32)> = None;

    for tick in 0..lowering_from + SHIPPED_CARRY.lower_ticks + 10 {
        if tick == lowering_from {
            ease.aim(SHIPPED_LOW_READY, SHIPPED_CARRY.lower_ticks);
        }
        ease.step();
        source.advance(model, tick_seconds());
        let (raised, swing) = (ease.raised(), clip_chest(&source));

        let nodes = hung(
            model,
            &source,
            &standing_view(0.0),
            &ease.pose(),
            (Anchor::Shoulder, raised),
        );

        let chest = chest_of(&nodes);
        assert_chest(
            chest,
            (1.0 - 0.9 * raised) * swing,
            &format!("tick {tick}, raised {raised}"),
        );
        if let Some((last_chest, last_swing, last_raised)) = last {
            let clip_moved = degrees_apart(swing, last_swing);
            let ease_moved = 0.9 * TWIST_DEGREES * (raised - last_raised).abs();
            let moved = degrees_apart(chest, last_chest);
            assert!(
                moved <= clip_moved + ease_moved + 1.0,
                "tick {tick}: the chest jumped {moved} degrees; the clip moved {clip_moved} and \
                 the ease {ease_moved}"
            );
        }
        last = Some((chest, swing, raised));
    }
    assert!(
        ease.raised().abs() < 1e-6,
        "the rifle ends lowered, raised {}",
        ease.raised()
    );
}

#[test]
fn both_hands_stay_on_a_lowered_rifle_in_every_gait() {
    let rifle = rifle();
    let model = twisted();
    let first_person = drawn_nodes_held(
        model,
        &animator(model),
        &standing_view(0.0),
        tuning(),
        None,
        &SHIPPED_LOW_READY,
    );
    let level_bore = bore_heading(&first_person, &rifle);
    for clip in GAIT_CLIPS {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            for pitch in PITCHES {
                let nodes = hung(
                    model,
                    source,
                    &standing_view(pitch),
                    &SHIPPED_LOW_READY,
                    (Anchor::Shoulder, 0.0),
                );

                let left = point(&nodes, LEFT_HAND.hold);
                let handguard = rifle_point(&nodes, &rifle, LEFT_HAND.grip);
                assert!(
                    left.distance(handguard) <= GRIP_TOLERANCE,
                    "{clip} at tick {tick}, aiming {pitch} degrees up: the left hand is {} m off \
                     the lowered rifle",
                    left.distance(handguard)
                );
            }
            let nodes = hung(
                model,
                source,
                &standing_view(0.0),
                &SHIPPED_LOW_READY,
                (Anchor::Shoulder, 0.0),
            );
            let turned = bore_heading(&nodes, &rifle);
            assert!(
                degrees_apart(turned, level_bore + clip_chest(source)) <= 2.0,
                "{clip} at tick {tick}: the lowered rifle points {} degrees, expected {} (it turns \
                 with the chest)",
                turned.to_degrees(),
                (level_bore + clip_chest(source)).to_degrees()
            );
        }
    }
}

/// The heading about the vertical of the rifle's bore, from its grip to its muzzle.
fn bore_heading(nodes: &[Affine3A], rifle: &Model) -> f32 {
    let bore = rifle_point(nodes, rifle, "muzzle") - rifle_point(nodes, rifle, RIFLE_HAND.grip);
    bore.x.atan2(bore.z)
}

fn bits(nodes: &[Affine3A]) -> Vec<u32> {
    nodes
        .iter()
        .flat_map(|at| at.to_cols_array().map(f32::to_bits))
        .collect()
}

#[test]
fn the_view_anchor_draws_first_person_bit_equal_to_before() {
    let first_person_body = load(PLAYER_BODY);
    let low_pose = |model: &Model| low_animator(model, &SHIPPED_LOW_STANCE);
    for model in [&first_person_body, twisted()] {
        for clip in GAIT_CLIPS {
            for (tick, source) in strides(model, clip).iter().enumerate() {
                for pitch in PITCHES {
                    for pose in [HeldPose::SHOULDERED, SHIPPED_LOW_READY] {
                        for raised in [0.0, 1.0] {
                            let drawn = Drawn {
                                lean: super::test_fixtures::lean_toward(LeanSide::Right, 10.0),
                                ..standing_view(pitch)
                            };

                            let anchored =
                                hung(model, source, &drawn, &pose, (Anchor::View, raised));

                            let before =
                                drawn_nodes_held(model, source, &drawn, tuning(), None, &pose);
                            assert_eq!(
                                bits(&anchored),
                                bits(&before),
                                "{clip} at tick {tick}, aiming {pitch} degrees up, raised {raised}"
                            );
                            let low_body = low_pose(model);
                            let low = LowBody {
                                animator: &low_body,
                                place: LowPlace::at(&SHIPPED_LOW_STANCE, 1.0),
                            };
                            let crouched = crouched_view(pitch);
                            let anchored_low = drawn_nodes_low_anchored(
                                model,
                                source,
                                &low,
                                &crouched,
                                tuning(),
                                None,
                                Hang {
                                    pose: &pose,
                                    anchor: Anchor::View,
                                    raised,
                                    work: None,
                                },
                            );
                            let before_low = drawn_nodes_low(
                                model,
                                source,
                                &low,
                                &crouched,
                                tuning(),
                                None,
                                &pose,
                            );
                            assert_eq!(
                                bits(&anchored_low),
                                bits(&before_low),
                                "crouched, {clip} at tick {tick}, aiming {pitch} degrees up"
                            );
                        }
                    }
                }
            }
        }
    }
}

/// `source` playing `clip` over the upper body, `tick` ticks in.
fn reloading(model: &Model, mut source: Animator, clip: &str, tick: u32) -> Animator {
    let ticks = NonZeroU32::new(STAGE_TICKS).expect("a stage runs for ticks");
    play_upper_body_action(model, &mut source, clip, ticks);
    for _ in 0..tick {
        source.advance(model, tick_seconds());
    }
    source
}

/// Where `hold_l` is in the rifle's own frame.
fn left_hand_on_rifle(nodes: &[Affine3A], rifle: &Model) -> Vec3 {
    rifle_at(nodes, rifle)
        .inverse()
        .transform_point3(point(nodes, LEFT_HAND.hold))
}

#[test]
fn a_reload_seen_from_outside_moves_the_hand_on_the_rifle_as_first_person_does() {
    let rifle = rifle();
    let model = twisted();
    let view = standing_view(0.0);
    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        let clip = reload_clip(stage);
        for tick in SEEN_TICKS {
            let jogging = reloading(model, gait(model, "rifle_jog"), clip, tick);
            let standing = animator(model);
            let still = hung(
                model,
                &standing,
                &view,
                &HeldPose::SHOULDERED,
                (Anchor::View, 1.0),
            );
            let first_person = hung(
                model,
                &jogging,
                &view,
                &HeldPose::SHOULDERED,
                (Anchor::View, 1.0),
            );

            let outside = hung(
                model,
                &jogging,
                &view,
                &HeldPose::SHOULDERED,
                (Anchor::Shoulder, 1.0),
            );

            let what = format!("{clip} tick {tick}");
            let hand = left_hand_on_rifle(&outside, &rifle);
            let hand_in_first_person = left_hand_on_rifle(&first_person, &rifle);
            assert!(
                hand.distance(hand_in_first_person) <= GRIP_TOLERANCE,
                "{what}: the left hand is at {hand:?} on the rifle, in first person {hand_in_first_person:?}"
            );
            let stock = stock_from_shoulder(&outside, &rifle);
            let place = stock_from_shoulder(&still, &rifle);
            assert!(
                stock.distance(place) <= STOCK_REACH,
                "{what}: the stock is {} m from where the reload puts it in the shoulder",
                stock.distance(place)
            );
        }
    }
}

#[test]
fn two_runs_with_the_same_inputs_pose_every_rifle_the_same() {
    let run = || {
        let model = twisted();
        let mut ease = HeldPoseEase::new(HeldPose::SHOULDERED);
        let mut source = gait(model, "rifle_jog");
        let mut posed = Vec::new();
        for tick in 0..60 {
            if tick == 20 {
                ease.aim(SHIPPED_LOW_READY, SHIPPED_CARRY.lower_ticks);
            }
            ease.step();
            source.advance(model, tick_seconds());
            let standing = hung(
                model,
                &source,
                &standing_view(10.0),
                &ease.pose(),
                (Anchor::Shoulder, ease.raised()),
            );
            let crouched = hung_low(
                model,
                &source,
                &crouched_view(10.0),
                &ease.pose(),
                (Anchor::Shoulder, ease.raised()),
            );
            posed.push((bits(&standing), bits(&crouched)));
        }
        posed
    };

    let (first, second) = (run(), run());

    assert_eq!(first, second);
}

#[test]
fn steadying_the_chest_leaves_the_head_facing_as_the_clip_has_it() {
    let model = twisted();
    let head = bone(model, Bone::Head);
    for clip in GAIT_CLIPS {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            for raised in [1.0, 0.0] {
                for pitch in PITCHES {
                    let drawn = standing_view(pitch);
                    let mut pitched = source.clone();
                    pitched.set_aim_pitch(body_pitch(drawn.pitch, &SHIPPED_HELD_BODY));
                    let facing = heading_of(pitched.pose(model).nodes()[head]);

                    let nodes = hung(
                        model,
                        source,
                        &drawn,
                        &HeldPose::SHOULDERED,
                        (Anchor::Shoulder, raised),
                    );

                    let got = heading_of(nodes[head]);
                    assert!(
                        degrees_apart(got, facing) <= 1.0,
                        "{clip} at tick {tick}, raised {raised}, aiming {pitch} degrees up: the \
                         head faces {} degrees, the clip has {}",
                        got.to_degrees(),
                        facing.to_degrees()
                    );
                }
            }
        }
    }
}

/// The shouldered pose and the shipped low-ready, `raised` of the way from low-ready to shouldered.
fn mid_pose(raised: f32) -> HeldPose {
    let lowered = 1.0 - raised;
    HeldPose {
        down: SHIPPED_LOW_READY.down * lowered,
        back: SHIPPED_LOW_READY.back * lowered,
        side: SHIPPED_LOW_READY.side * lowered,
        pitch: SHIPPED_LOW_READY.pitch * lowered,
        yaw: SHIPPED_LOW_READY.yaw * lowered,
        roll: SHIPPED_LOW_READY.roll * lowered,
    }
}

#[test]
fn a_rifle_raised_part_way_keeps_both_hands_on_it_and_the_chest_between_its_ends() {
    let rifle = rifle();
    let model = twisted();
    for (tick, source) in strides(model, "rifle_jog").iter().enumerate() {
        let swing = clip_chest(source);
        for pitch in PITCHES {
            let mut last: Option<(f32, f32)> = None;
            for step in 5..=15 {
                let raised = step as f32 * 0.05;

                let nodes = hung(
                    model,
                    source,
                    &standing_view(pitch),
                    &mid_pose(raised),
                    (Anchor::Shoulder, raised),
                );

                let what = format!("tick {tick}, aiming {pitch} degrees up, raised {raised}");
                let chest = chest_of(&nodes);
                assert_chest(chest, (1.0 - 0.9 * raised) * swing, &what);
                let left = point(&nodes, LEFT_HAND.hold);
                let handguard = rifle_point(&nodes, &rifle, LEFT_HAND.grip);
                assert!(
                    left.distance(handguard) <= GRIP_TOLERANCE,
                    "{what}: the left hand is {} m off the handguard",
                    left.distance(handguard)
                );
                let right = point(&nodes, RIFLE_HAND.hold);
                let grip = rifle_point(&nodes, &rifle, RIFLE_HAND.grip);
                assert!(right.distance(grip) <= GRIP_TOLERANCE, "{what}: right hand");
                if let Some((last_chest, last_raised)) = last {
                    let allowed = 0.9 * TWIST_DEGREES * (raised - last_raised) + ANGLE_TOLERANCE;
                    assert!(
                        degrees_apart(chest, last_chest) <= allowed,
                        "{what}: the chest jumped {} degrees from raised {last_raised}",
                        degrees_apart(chest, last_chest)
                    );
                }
                last = Some((chest, raised));
            }
        }
    }
}

#[test]
fn the_upper_body_is_the_same_in_its_own_frame_at_every_world_yaw() {
    let rifle = rifle();
    let model = twisted();
    for crouched in [false, true] {
        for (tick, source) in strides(model, "rifle_jog").iter().enumerate().step_by(5) {
            let at = |yaw: f32, feet: Vec3| {
                let view = if crouched {
                    crouched_view(20.0)
                } else {
                    standing_view(20.0)
                };
                let drawn = Drawn {
                    yaw,
                    feet,
                    eye: feet + Vec3::Y * view.eye.y,
                    ..view
                };
                let hang = (Anchor::Shoulder, 0.5);
                if crouched {
                    hung_low(model, source, &drawn, &mid_pose(0.5), hang)
                } else {
                    hung(model, source, &drawn, &mid_pose(0.5), hang)
                }
            };
            let first = at(0.0, Vec3::ZERO);

            for (yaw, feet) in [
                (1.3, Vec3::new(5.0, 0.0, -3.0)),
                (PI, Vec3::new(-8.0, 1.0, 2.0)),
            ] {
                let turned = at(yaw, feet);

                let (stock, was) = (
                    stock_from_shoulder(&turned, &rifle),
                    stock_from_shoulder(&first, &rifle),
                );
                assert!(
                    stock.distance(was) < 0.001,
                    "crouched {crouched}, tick {tick}, yaw {yaw}: the stock is {stock:?} from the \
                     shoulder, at yaw 0 it is {was:?}"
                );
                let hand = |nodes: &[Affine3A]| {
                    point(nodes, LEFT_HAND.hold).distance(rifle_point(
                        nodes,
                        &rifle,
                        LEFT_HAND.grip,
                    ))
                };
                assert!(
                    (hand(&turned) - hand(&first)).abs() < 0.001,
                    "crouched {crouched}, tick {tick}, yaw {yaw}: the left hand is off the \
                     handguard by {}, at yaw 0 by {}",
                    hand(&turned),
                    hand(&first)
                );
            }
        }
    }
}

#[test]
fn an_enemy_aimed_far_past_the_body_limit_keeps_the_rifle_in_the_shoulder() {
    let rifle = rifle();
    let model = twisted();
    let still = CASES[0].still();
    let (stock_place, hand_place) = (
        stock_from_shoulder(&still, &rifle),
        hand_from_shoulder(&still),
    );
    for clip in ["rifle_walk", "rifle_run"] {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            for pitch in [-70.0_f32, 70.0] {
                let nodes = hung(
                    model,
                    source,
                    &standing_view(pitch),
                    &HeldPose::SHOULDERED,
                    (Anchor::Shoulder, 1.0),
                );

                let what = format!("{clip} at tick {tick}, aiming {pitch} degrees up");
                assert!(
                    nodes
                        .iter()
                        .all(|at| at.to_cols_array().iter().all(|v| v.is_finite())),
                    "{what}: a node is not finite"
                );
                let turn = Quat::from_rotation_x(-pitch.to_radians());
                let hand = hand_from_shoulder(&nodes);
                assert!(
                    hand.distance(turn * hand_place) <= GRIP_TOLERANCE,
                    "{what}: the right hand is {} m from the rifle's place",
                    hand.distance(turn * hand_place)
                );
                let stock = stock_from_shoulder(&nodes, &rifle);
                assert!(
                    stock.distance(turn * stock_place) <= STOCK_REACH,
                    "{what}: the stock is {} m from its place in the shoulder",
                    stock.distance(turn * stock_place)
                );
            }
        }
    }
}

#[test]
fn a_crouched_body_part_way_through_a_stance_change_puts_the_rifle_where_the_low_rule_does() {
    let rifle = rifle();
    let model = twisted();
    let idle = animator(model);
    let low_pose = low_animator(model, &SHIPPED_LOW_STANCE);
    let mut places = Vec::new();
    for blend in [0.0, 0.5, 1.0] {
        let place = LowPlace::at(&SHIPPED_LOW_STANCE, blend);
        let low = LowBody {
            animator: &low_pose,
            place,
        };
        let rule = drawn_nodes_low(
            model,
            &idle,
            &low,
            &crouched_view(0.0),
            tuning(),
            None,
            &HeldPose::SHOULDERED,
        );
        let want = stock_from_shoulder(&rule, &rifle);
        places.push(want);

        for (tick, source) in strides(model, "rifle_jog").iter().enumerate() {
            for raised in [0.5, 1.0] {
                let pose = mid_pose(raised);
                let nodes = drawn_nodes_low_anchored(
                    model,
                    source,
                    &low,
                    &crouched_view(0.0),
                    tuning(),
                    None,
                    Hang {
                        pose: &HeldPose::SHOULDERED,
                        anchor: Anchor::Shoulder,
                        raised,
                        work: None,
                    },
                );
                let what = format!("blend {blend}, tick {tick}, raised {raised}");
                let stock = stock_from_shoulder(&nodes, &rifle);
                assert!(
                    stock.distance(want) <= STOCK_REACH,
                    "{what}: the stock is {} m from where the low rule puts it",
                    stock.distance(want)
                );
                let eased = drawn_nodes_low_anchored(
                    model,
                    source,
                    &low,
                    &crouched_view(0.0),
                    tuning(),
                    None,
                    Hang {
                        pose: &pose,
                        anchor: Anchor::Shoulder,
                        raised,
                        work: None,
                    },
                );
                let left = point(&eased, LEFT_HAND.hold);
                let handguard = rifle_point(&eased, &rifle, LEFT_HAND.grip);
                assert!(
                    left.distance(handguard) <= GRIP_TOLERANCE,
                    "{what}: the left hand is {} m off the handguard",
                    left.distance(handguard)
                );
            }
        }
    }
    assert!(
        places[0].distance(places[2]) > 0.03,
        "the stance change moves the rifle back {} m, the low rule moves it 5 cm",
        places[0].distance(places[2])
    );
}

#[test]
fn the_same_animator_state_poses_the_same_nodes_every_time() {
    let model = twisted();
    let source = strides(model, "rifle_jog")[7].clone();
    let other = strides(model, "rifle_walk")[3].clone();
    let pose = mid_pose(0.4);
    let pose_both = |source: &Animator| {
        let hang = (Anchor::Shoulder, 0.4);
        (
            bits(&hung(model, source, &standing_view(15.0), &pose, hang)),
            bits(&hung_low(model, source, &crouched_view(15.0), &pose, hang)),
        )
    };

    let first = pose_both(&source);
    let _in_between = pose_both(&other);
    let again = pose_both(&source);
    let cloned = pose_both(&source.clone());

    assert_eq!(first, again, "posed twice");
    assert_eq!(first, cloned, "posed from a clone");
}

/// How far the test body's chest bone rests turned about the vertical, in degrees.
const REST_TWIST_DEGREES: f32 = 20.0;

/// The full body whose chest bone rests twisted, its idle and gait clips turning it about that
/// rest.
fn rested() -> &'static Model {
    static RESTED: OnceLock<Model> = OnceLock::new();
    RESTED.get_or_init(|| {
        crate::test_support::model_with_chest_rest_twist(
            crate::body::BODY,
            &GAIT_CLIPS,
            TWIST_DEGREES,
            REST_TWIST_DEGREES,
        )
    })
}

/// `angle` wrapped to `[-PI, PI)`.
fn wrapped(angle: f32) -> f32 {
    (angle + PI).rem_euclid(TAU) - PI
}

/// How far the chest of `nodes` is turned past its rest, in radians.
fn chest_past_rest(model: &Model, nodes: &[Affine3A]) -> f32 {
    wrapped(chest_in(model, nodes) - REST_TWIST_DEGREES.to_radians())
}

#[test]
fn a_chest_that_rests_twisted_keeps_a_tenth_of_its_swing_from_its_rest() {
    let model = rested();
    for (tick, source) in strides(model, "rifle_jog").iter().enumerate() {
        let swing = chest_past_rest(model, source.pose(model).nodes());

        let nodes = hung(
            model,
            source,
            &standing_view(0.0),
            &HeldPose::SHOULDERED,
            (Anchor::Shoulder, 1.0),
        );

        assert_chest(
            chest_past_rest(model, &nodes),
            0.1 * swing,
            &format!("tick {tick}, past its rest"),
        );
    }
}

#[test]
fn a_lowered_rifle_turns_by_the_chests_swing_past_its_rest_only() {
    let rifle = rifle();
    let model = rested();
    let first_person = drawn_nodes_held(
        model,
        &animator(model),
        &standing_view(0.0),
        tuning(),
        None,
        &SHIPPED_LOW_READY,
    );
    let level_bore = bore_heading(&first_person, &rifle);
    for (tick, source) in strides(model, "rifle_jog").iter().enumerate() {
        let swing = chest_past_rest(model, source.pose(model).nodes());

        let nodes = hung(
            model,
            source,
            &standing_view(0.0),
            &SHIPPED_LOW_READY,
            (Anchor::Shoulder, 0.0),
        );

        let turned = bore_heading(&nodes, &rifle);
        assert!(
            degrees_apart(turned, level_bore + swing) <= 2.0,
            "tick {tick}: the lowered rifle points {} degrees, expected {}",
            turned.to_degrees(),
            (level_bore + swing).to_degrees()
        );
        let left = point(&nodes, LEFT_HAND.hold);
        let handguard = rifle_point(&nodes, &rifle, LEFT_HAND.grip);
        assert!(
            left.distance(handguard) <= GRIP_TOLERANCE,
            "tick {tick}: the left hand is {} m off the handguard",
            left.distance(handguard)
        );
    }
}

#[test]
fn a_chest_that_rests_twisted_does_not_jump_as_the_rifle_comes_to_fully_lowered() {
    let model = rested();
    for (tick, source) in strides(model, "rifle_jog").iter().enumerate() {
        let chest = |raised: f32| {
            let nodes = hung(
                model,
                source,
                &standing_view(0.0),
                &mid_pose(raised),
                (Anchor::Shoulder, raised),
            );
            chest_in(model, &nodes)
        };

        let (down, almost) = (chest(0.0), chest(0.01));

        assert!(
            degrees_apart(down, almost) <= 0.9 * 0.01 * TWIST_DEGREES + ANGLE_TOLERANCE,
            "tick {tick}: the chest jumps from {} to {} degrees as raised leaves 0",
            down.to_degrees(),
            almost.to_degrees()
        );
        assert_chest(
            down,
            chest_in(model, source.pose(model).nodes()),
            &format!("tick {tick}, lowered"),
        );
    }
}

/// How far, in degrees, the test body's idle and gait clips all hold the chest turned.
const STANCE_DEGREES: f32 = 13.0;

/// The full body whose `rifle_idle` and gait clips all hold the chest turned [`STANCE_DEGREES`],
/// the gaits swinging [`TWIST_DEGREES`] either side of it. The bone rests square, as a body whose
/// standing pose is turned past its rest does.
fn stanced() -> &'static Model {
    static STANCED: OnceLock<Model> = OnceLock::new();
    STANCED.get_or_init(|| {
        crate::test_support::model_with_stance_turn(
            crate::body::BODY,
            &GAIT_CLIPS,
            TWIST_DEGREES,
            STANCE_DEGREES,
        )
    })
}

/// How far the left hand's hold is from the handguard, and the right hand's from where `still`
/// has it from the shoulder after `pitch_degrees`, on `nodes` of `model`.
fn hand_errors(
    model: &Model,
    nodes: &[Affine3A],
    still: &[Affine3A],
    pitch_degrees: f32,
) -> (f32, f32) {
    let rifle = rifle();
    let at =
        |nodes: &[Affine3A], name: &str| -> Vec3 { nodes[node(model, name)].translation.into() };
    let pose = FramePose::from_nodes(Affine3A::IDENTITY, nodes.to_vec());
    let placed = rifle_transform(model, &pose, &rifle).expect("the rifle has grip_r");
    let handguard = placed.transform_point3(point_of(&rifle, LEFT_HAND.grip));
    let left = at(nodes, LEFT_HAND.hold).distance(handguard);
    let from_shoulder = |nodes: &[Affine3A]| at(nodes, "hold_r") - at(nodes, "upperarm_r");
    let wanted = Quat::from_rotation_x(-pitch_degrees.to_radians()) * from_shoulder(still);
    (left, from_shoulder(nodes).distance(wanted))
}

#[test]
fn a_raised_rifle_keeps_the_turn_the_standing_pose_gives_the_chest() {
    let model = stanced();
    let still = drawn_nodes_held(
        model,
        &animator(model),
        &standing_view(0.0),
        tuning(),
        None,
        &HeldPose::SHOULDERED,
    );
    let drawn = standing_view(0.0);

    let standing = hung(
        model,
        &animator(model),
        &drawn,
        &HeldPose::SHOULDERED,
        (Anchor::Shoulder, 1.0),
    );
    assert_chest(
        chest_in(model, &standing),
        STANCE_DEGREES.to_radians(),
        "standing still",
    );
    let (left, right) = hand_errors(model, &standing, &still, 0.0);
    assert!(
        left <= GRIP_TOLERANCE && right <= GRIP_TOLERANCE,
        "standing still: the left hand is {left} m off the handguard, the right {right} m off its \
         place"
    );

    let stance = STANCE_DEGREES.to_radians();
    for clip in GAIT_CLIPS {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            let clip_turn = chest_in(model, source.pose(model).nodes());
            for pitch in PITCHES {
                let nodes = hung(
                    model,
                    source,
                    &standing_view(pitch),
                    &HeldPose::SHOULDERED,
                    (Anchor::Shoulder, 1.0),
                );
                let what = format!("{clip} at tick {tick}, aiming {pitch} degrees up");
                if pitch == 0.0 {
                    assert_chest(
                        chest_in(model, &nodes),
                        stance + 0.1 * wrapped(clip_turn - stance),
                        &what,
                    );
                }
                let (left, right) = hand_errors(model, &nodes, &still, pitch);
                assert!(
                    left <= GRIP_TOLERANCE && right <= GRIP_TOLERANCE,
                    "{what}: the left hand is {left} m off the handguard, the right {right} m off \
                     its place"
                );
            }
        }
    }
}

/// How far the shoulder and both hands move, in metres, between two poses of the same body.
fn moved(a: &[Affine3A], b: &[Affine3A]) -> f32 {
    let at = |nodes: &[Affine3A], name: &str| -> Vec3 {
        nodes[node(twisted(), name)].translation.into()
    };
    ["upperarm_r", "upperarm_l", LEFT_HAND.hold, RIFLE_HAND.hold]
        .into_iter()
        .map(|name| at(a, name).distance(at(b, name)))
        .fold(0.0, f32::max)
}

#[test]
fn the_body_does_not_jump_as_the_rifle_finishes_lowering_at_any_aim() {
    let model = twisted();
    let rifle = rifle();
    for clip in GAIT_CLIPS {
        for (tick, source) in strides(model, clip).iter().enumerate() {
            for pitch in PITCHES {
                let pose_at = |raised: f32| {
                    hung(
                        model,
                        source,
                        &standing_view(pitch),
                        &mid_pose(raised),
                        (Anchor::Shoulder, raised),
                    )
                };
                let (down, almost) = (pose_at(0.0), pose_at(0.001));
                let jump = moved(&down, &almost);
                assert!(
                    jump <= 0.01,
                    "{clip} at tick {tick}, aiming {pitch} degrees up: a shoulder or hand moves \
                     {jump} m as raised leaves 0"
                );
                let pose = FramePose::from_nodes(Affine3A::IDENTITY, down.clone());
                let placed = rifle_transform(model, &pose, &rifle).expect("the rifle has grip_r");
                let handguard = placed.transform_point3(point_of(&rifle, LEFT_HAND.grip));
                let left: Vec3 = down[node(model, LEFT_HAND.hold)].translation.into();
                assert!(
                    left.distance(handguard) <= GRIP_TOLERANCE,
                    "{clip} at tick {tick}, aiming {pitch} degrees up: the left hand is {} m off \
                     the lowered rifle",
                    left.distance(handguard)
                );
            }
        }
    }
}

#[test]
fn the_still_pose_worked_out_at_load_gives_the_nodes_the_per_call_path_does() {
    for model in [twisted(), stanced(), rested()] {
        let stored = StillHolds::load(model);
        for clip in GAIT_CLIPS {
            for (tick, source) in strides(model, clip).iter().enumerate() {
                for pitch in PITCHES {
                    for raised in [1.0, 0.4, 0.0] {
                        let pose = mid_pose(raised);
                        let hang = Hang {
                            pose: &pose,
                            anchor: Anchor::Shoulder,
                            raised,
                            work: None,
                        };
                        let drawn = standing_view(pitch);
                        let per_call =
                            drawn_nodes_anchored(model, source, &drawn, tuning(), None, hang);
                        let at_load = drawn_nodes_anchored_with(
                            model,
                            source,
                            &drawn,
                            tuning(),
                            None,
                            (hang, Some(&stored)),
                        );
                        assert_eq!(
                            bits(&per_call),
                            bits(&at_load),
                            "{clip} at tick {tick}, aiming {pitch} degrees up, raised {raised}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_running_action_is_posed_per_call_even_with_the_stored_still_pose() {
    let model = twisted();
    let stored = StillHolds::load(model);
    let source = reloading(
        model,
        gait(model, "rifle_walk"),
        reload_clip(Stage::Remove),
        12,
    );
    let hang = Hang {
        pose: &HeldPose::SHOULDERED,
        anchor: Anchor::Shoulder,
        raised: 1.0,
        work: None,
    };
    let drawn = standing_view(10.0);

    let per_call = drawn_nodes_anchored(model, &source, &drawn, tuning(), None, hang);
    let with_stored = drawn_nodes_anchored_with(
        model,
        &source,
        &drawn,
        tuning(),
        None,
        (hang, Some(&stored)),
    );

    assert_eq!(bits(&per_call), bits(&with_stored));
}

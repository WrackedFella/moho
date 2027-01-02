//! Where the elbows go: the pure rule over plain arms, the height cap, and the drawn body's arms.
//! The prone body over a real floor and the frame's own timing are in `game::tests`.

use std::num::NonZeroU32;

use proptest::prelude::*;

use super::checks::{View, skin_in_view};
use super::elbow_rest::{ELBOW_BALL_RADIUS, ElbowSurfaces, elbow_rest, surface_from_reach};
use super::elbow_rest::{direct_elbows, wrist_on_target};
use super::test_fixtures::{animator, held_models, load};
use super::view_anchor::arms;
use super::*;
use crate::test_support::{flat_floor, world_with};
use crate::tuning::{
    LowStance, SHIPPED_ELBOW_DROP_SPEED, SHIPPED_ELBOW_REST, SHIPPED_HELD_BODY, SHIPPED_LEAN,
    low_ready_for, low_stance_for,
};
use moho_level::anim::{Arm, HandTarget};
use searchlight_rules::Stance as Posture;

/// The rest direction of an arm on `side` (+1 the model's left, -1 its right): outward 0.05, down
/// 1, forward 0.25, in the character's frame.
fn rest_for(side: f32) -> Vec3 {
    Vec3::new(side * 0.05, -1.0, 0.25)
}

const UPPER: f32 = 0.28;
const FORE: f32 = 0.27;

/// How far, in degrees, a drawn elbow may be from the closing limit and still be at it.
const LIMIT_TOLERANCE_DEGREES: f32 = 3.0;

/// How far under the chord, in metres, an elbow must hang to count as hanging down.
const HANG: f32 = 0.02;

/// The drop the ball falls through in these tests, in metres.
const DROP: f32 = 1.0;

const DT: f32 = 1.0 / 60.0;

/// The circle an elbow can swing around: its centre on the shoulder-to-wrist line, its radius and
/// the line's unit direction.
fn circle(shoulder: Vec3, wrist: Vec3, upper: f32, fore: f32) -> (Vec3, f32, Vec3) {
    let chord = wrist - shoulder;
    let dist = chord.length();
    let along = chord / dist;
    let reach = (upper * upper - fore * fore + dist * dist) / (2.0 * dist);
    let radius = (upper * upper - reach * reach).max(0.0).sqrt();
    (shoulder + along * reach, radius, along)
}

/// `v` without its part along the unit `axis`.
fn square(v: Vec3, axis: Vec3) -> Vec3 {
    v - axis * v.dot(axis)
}

/// The direction the elbow closes to with nothing in the way: the rest direction's part square to
/// the line.
fn closing_limit(axis: Vec3, rest: Vec3) -> Vec3 {
    square(rest, axis).normalize()
}

/// The direction an arm on `side` along the unit `along` closes to with nothing in the way, as the
/// body's `rest` has it: the rest direction's part square to the line, or where the body carries the
/// side, its part square to the reference direction, turned with the arm from the reference.
fn carried_limit(rest: crate::tuning::ElbowRest, side: f32, along: Vec3) -> Vec3 {
    let dir = rest.direction(side);
    match rest.carried_from(side) {
        None => square(dir, along),
        Some(from) => glam::Quat::from_rotation_arc(from, along) * square(dir, from),
    }
}

/// Where the elbow is when it points along `direction` from the centre of its circle.
fn elbow_at(shoulder: Vec3, wrist: Vec3, direction: Vec3) -> Vec3 {
    let (centre, radius, _) = circle(shoulder, wrist, UPPER, FORE);
    centre + direction.normalize() * radius
}

/// An arm of `side`, from `shoulder_y` with the hand `drop` lower, `forward` ahead and `in_by` toward
/// the middle.
fn arm(side: f32, shoulder_y: f32, (drop, forward, in_by): (f32, f32, f32)) -> (Vec3, Vec3) {
    (
        Vec3::new(side * 0.2, shoulder_y, 0.0),
        Vec3::new(side * (0.2 - in_by), shoulder_y - drop, forward),
    )
}

/// The angle between two directions, in degrees.
fn degrees_between(a: Vec3, b: Vec3) -> f32 {
    a.normalize().angle_between(b.normalize()).to_degrees()
}

#[track_caller]
fn assert_same_direction(got: Vec3, want: Vec3, what: &str) {
    assert!(
        got.is_finite() && got.length() > 0.0,
        "{what}: the direction is {got:?}"
    );
    assert!(
        degrees_between(got, want) < 0.5,
        "{what}: the direction is {got:?}, expected {want:?}"
    );
}

#[test]
fn both_elbows_are_below_the_line_from_shoulder_to_hand() {
    let stances = [
        ("standing", 1.40, (0.25, 0.35, 0.10)),
        ("crouched", 0.95, (0.15, 0.30, 0.10)),
    ];

    for (name, shoulder_y, hand) in stances {
        for side in [1.0, -1.0] {
            let (shoulder, wrist) = arm(side, shoulder_y, hand);
            let rest = rest_for(side);

            let direction = elbow_rest(shoulder, wrist, UPPER, FORE, rest, None);

            let what = format!("{name}, side {side}");
            let (centre, radius, along) = circle(shoulder, wrist, UPPER, FORE);
            assert_same_direction(direction, closing_limit(along, rest), &what);
            assert!(
                direction.normalize().dot(along).abs() < 1e-3,
                "{what}: the direction {direction:?} is not square to the line"
            );
            let elbow = elbow_at(shoulder, wrist, direction);
            assert!(
                elbow.y < centre.y - HANG.max(radius * 0.5),
                "{what}: the elbow is at {} m, the line at {} m",
                elbow.y,
                centre.y
            );
        }
    }
}

/// A prone arm of `side`: shoulder 25 cm up, hand 5 cm lower and 35 cm ahead.
fn prone_arm(side: f32) -> (Vec3, Vec3) {
    arm(side, 0.25, (0.05, 0.35, 0.08))
}

/// The two angles, about the line, that put the elbow at height `height`, measured from `start`.
fn turns_to_height(shoulder: Vec3, wrist: Vec3, start: Vec3, height: f32) -> [f32; 2] {
    let (centre, radius, along) = circle(shoulder, wrist, UPPER, FORE);
    let start = start.normalize();
    let quarter = along.cross(start);
    let (a, b) = (start.y, quarter.y);
    let wanted = (height - centre.y) / radius;
    let phase = b.atan2(a);
    let spread = (wanted / a.hypot(b)).clamp(-1.0, 1.0).acos();
    let wrap = |angle: f32| {
        let turns = angle / std::f32::consts::TAU;
        (turns - turns.round()) * std::f32::consts::TAU
    };
    [wrap(phase + spread), wrap(phase - spread)]
}

/// The angle, about the line, the elbow direction `direction` is turned from `start`.
fn turn_between(shoulder: Vec3, wrist: Vec3, start: Vec3, direction: Vec3) -> f32 {
    let (_, _, along) = circle(shoulder, wrist, UPPER, FORE);
    let (start, direction) = (start.normalize(), direction.normalize());
    along
        .dot(start.cross(direction))
        .atan2(start.dot(direction))
}

#[test]
fn a_prone_elbow_that_reaches_the_surface_rests_on_it_and_none_sinks_in() {
    let ramp_rise = 0.4 * 10.0_f32.to_radians().tan();
    let surfaces = [
        ("a flat floor", [0.10, 0.10]),
        ("a 10 degree ramp", [0.10 + ramp_rise, 0.10]),
    ];

    for (name, [left_surface, right_surface]) in surfaces {
        for (side, surface) in [(1.0, left_surface), (-1.0, right_surface)] {
            let (shoulder, wrist) = prone_arm(side);
            let rest = rest_for(side);
            let (_, _, along) = circle(shoulder, wrist, UPPER, FORE);
            let limit = closing_limit(along, rest);
            let what = format!("{name}, side {side}");
            assert!(
                elbow_at(shoulder, wrist, limit).y < surface - 0.02,
                "{what}: the closing limit is not under the surface, so the case tests nothing"
            );

            let direction = elbow_rest(shoulder, wrist, UPPER, FORE, rest, Some(surface));

            assert!(
                direction.is_finite() && direction.length() > 0.0,
                "{what}: {direction:?}"
            );
            let elbow = elbow_at(shoulder, wrist, direction);
            assert!(
                elbow.y >= surface - 1e-3,
                "{what}: the elbow is at {} m, under the surface at {surface} m",
                elbow.y
            );
            assert!(
                (elbow.y - surface).abs() < 2e-3,
                "{what}: the elbow is at {} m, not resting on the surface at {surface} m",
                elbow.y
            );
            let turn = turn_between(shoulder, wrist, limit, direction);
            let least = turns_to_height(shoulder, wrist, limit, surface)
                .into_iter()
                .map(f32::abs)
                .fold(f32::INFINITY, f32::min);
            assert!(
                (turn.abs() - least).abs() < 0.01,
                "{what}: the elbow turned {turn} rad from its limit, the smaller turn is {least}"
            );
        }
    }
}

#[test]
fn over_a_hole_the_elbow_stops_at_its_rest_direction() {
    for side in [1.0, -1.0] {
        let (shoulder, wrist) = prone_arm(side);
        let rest = rest_for(side);
        let (_, radius, along) = circle(shoulder, wrist, UPPER, FORE);
        let limit = closing_limit(along, rest);

        for (what, surface) in [("nothing below", None), ("a surface far below", Some(-2.0))] {
            let direction = elbow_rest(shoulder, wrist, UPPER, FORE, rest, surface);

            let what = format!("side {side}, {what}");
            assert_same_direction(direction, limit, &what);
            let elbow = elbow_at(shoulder, wrist, direction);
            assert!(
                (elbow.distance(shoulder) - UPPER).abs() < 1e-3
                    && (elbow.distance(wrist) - FORE).abs() < 1e-3,
                "{what}: the arm's bones changed length"
            );
            assert!(
                square(elbow - shoulder, along).length() > radius - 1e-3,
                "{what}: the arm folded in"
            );
        }
    }
}

#[test]
fn at_the_edge_of_a_hole_the_elbow_moves_no_faster_than_the_cap() {
    let per_step = SHIPPED_ELBOW_DROP_SPEED * DT;
    let falls = [("nothing below", None), ("a surface far lower", Some(-0.5))];

    for (what, read) in falls {
        let mut held = ElbowSurfaces::default();
        let mut shown = held.advance([Some(0.10), Some(0.10)], DT, SHIPPED_ELBOW_DROP_SPEED);
        assert_eq!(shown, [Some(0.10), Some(0.10)], "{what}: the first read");
        let start = 0.10;
        let mut previous = start;

        for step in 1..=10 {
            shown = held.advance([read, Some(0.10)], DT, SHIPPED_ELBOW_DROP_SPEED);

            let Some(height) = shown[0] else {
                panic!("{what}, step {step}: the height vanished at once instead of dropping");
            };
            assert!(
                previous - height <= per_step + 1e-6,
                "{what}, step {step}: the height fell from {previous} to {height}, more than \
                 {per_step}"
            );
            previous = height;
            assert_eq!(
                shown[1],
                Some(0.10),
                "{what}, step {step}: the other arm's surface held still"
            );
        }

        assert!(
            start - previous >= 0.9 * 10.0 * per_step,
            "{what}: after 10 steps the height is {previous}, it should be falling at the cap"
        );
    }
}

#[test]
fn an_elbow_never_sinks_into_ground_that_rises() {
    let (shoulder, wrist) = prone_arm(-1.0);
    let rest = rest_for(-1.0);
    let mut held = ElbowSurfaces::default();
    held.advance([Some(0.02), Some(0.02)], DT, SHIPPED_ELBOW_DROP_SPEED);

    for step in 1..=30 {
        let read = 0.02 + 0.012 * step as f32;

        let shown = held.advance([Some(read), Some(read)], DT, SHIPPED_ELBOW_DROP_SPEED);

        let height = shown[1].expect("a surface under the elbow");
        assert!(
            height >= read - 1e-6,
            "step {step}: the elbow rests on {height}, under the ground at {read}"
        );
        let direction = elbow_rest(shoulder, wrist, UPPER, FORE, rest, Some(height));
        let elbow = elbow_at(shoulder, wrist, direction);
        assert!(
            elbow.y >= read - 1e-3,
            "step {step}: the elbow is at {} m, in the ground at {read} m",
            elbow.y
        );
    }
}

#[test]
fn a_reset_cap_forgets_the_heights_it_held() {
    let mut held = ElbowSurfaces::default();
    held.advance([Some(0.3), Some(0.3)], DT, SHIPPED_ELBOW_DROP_SPEED);
    held.advance([Some(0.3), Some(0.3)], DT, SHIPPED_ELBOW_DROP_SPEED);

    held.reset();
    let shown = held.advance([Some(0.0), Some(0.0)], DT, SHIPPED_ELBOW_DROP_SPEED);

    assert_eq!(shown, [Some(0.0), Some(0.0)], "no fall from the old height");
}

#[test]
fn an_elbow_against_a_wall_keeps_its_rest_direction() {
    let (shoulder, wrist) = prone_arm(1.0);
    let rest = rest_for(1.0);
    let from = Vec3::new(0.3, 0.3, 0.0);
    let against_a_wall = world_with(&[
        (Vec3::new(-5.0, -1.0, -5.0), Vec3::new(5.0, 0.0, 5.0)),
        (Vec3::new(0.32, 0.0, -1.0), Vec3::new(1.0, 1.0, 1.0)),
    ]);
    assert_eq!(
        against_a_wall.ball_reach(from, Vec3::NEG_Y, DROP, ELBOW_BALL_RADIUS),
        0.0,
        "the ball starts against the wall's face"
    );
    let nothing_below = world_with(&[]);
    let open_floor = flat_floor();
    let drop = |world: &moho_physics::PhysicsWorld| {
        let reach = world.ball_reach(from, Vec3::NEG_Y, DROP, ELBOW_BALL_RADIUS);
        surface_from_reach(from.y, reach, DROP)
    };

    let floor = drop(&open_floor).expect("a floor 30 cm down is a surface");
    assert!(
        (floor - ELBOW_BALL_RADIUS).abs() < 1e-3,
        "a ball on a floor at 0 rests at {floor} m, its radius up"
    );
    let wall = drop(&against_a_wall);
    let hole = drop(&nothing_below);

    assert_eq!(
        wall, None,
        "a ball that starts against something is no surface"
    );
    assert_eq!(hole, None, "a ball that falls the whole way is no surface");
    let free = elbow_rest(shoulder, wrist, UPPER, FORE, rest, None);
    assert_same_direction(
        elbow_rest(shoulder, wrist, UPPER, FORE, rest, wall),
        free,
        "beside a wall",
    );
    let lifted = elbow_rest(shoulder, wrist, UPPER, FORE, rest, Some(from.y));
    assert!(
        degrees_between(free, lifted) > 5.0,
        "reading 0 as a height would have lifted the elbow, so the case tests the wall"
    );
}

/// A direction the rule gave is right when it is finite and non-zero.
fn is_a_direction(direction: Vec3) -> bool {
    direction.is_finite() && direction.length() > 0.0
}

#[test]
fn a_direction_is_finite_and_non_zero_when_the_arm_gives_no_side() {
    let rest = Vec3::new(0.05, -1.0, 0.25);
    let shoulder = Vec3::new(0.2, 1.0, 0.1);
    let along = rest.normalize();
    let cases = [
        ("along the rest direction", shoulder + along * 0.4),
        (
            "along the rest direction, the other way",
            shoulder - along * 0.4,
        ),
        ("the hand on the shoulder", shoulder),
        (
            "a straight arm",
            shoulder + Vec3::new(0.3, -0.2, 0.4).normalize() * (UPPER + FORE),
        ),
    ];

    for (what, wrist) in cases {
        for surface in [None, Some(0.0), Some(-3.0), Some(shoulder.y)] {
            let direction = elbow_rest(shoulder, wrist, UPPER, FORE, rest, surface);

            assert!(
                is_a_direction(direction),
                "{what}, surface {surface:?}: {direction:?}"
            );
            assert_same_direction(direction, rest, what);
        }
    }

    let point = (-1.0e4_f32..1.0e4, -1.0e4_f32..1.0e4, -1.0e4_f32..1.0e4)
        .prop_map(|(x, y, z)| Vec3::new(x, y, z));
    let mut runner = proptest::test_runner::TestRunner::default();
    runner
        .run(
            &(
                point.clone(),
                point,
                0.05_f32..1.0,
                0.05_f32..1.0,
                proptest::option::of(-1.0e4_f32..1.0e4),
            ),
            |(shoulder, wrist, upper, fore, surface)| {
                let direction = elbow_rest(shoulder, wrist, upper, fore, rest, surface);

                prop_assert!(is_a_direction(direction), "{:?}", direction);
                Ok(())
            },
        )
        .expect("every finite arm gets a direction");
}

// The drawn body.

/// A body the tests pose.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stand {
    Standing,
    Crouched,
    /// Lying over a flat floor whose top is at 0 m.
    Prone,
}

impl Stand {
    /// The low stance this body is posed in, `None` standing.
    fn low_stance(self) -> Option<&'static LowStance> {
        match self {
            Self::Standing => None,
            Self::Crouched => low_stance_for(Posture::Crouched),
            Self::Prone => low_stance_for(Posture::Prone),
        }
    }

    /// The rest direction this body's elbows close toward.
    fn elbow_rest(self) -> crate::tuning::ElbowRest {
        self.low_stance()
            .map_or(SHIPPED_ELBOW_REST, |stance| stance.elbow_rest)
    }

    /// The ground under the body: a prone body's elbows find the floor, the others' never do.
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
        lowered(low_ready_for(posture), blend)
    }
}

/// `ready` `blend` of the way from shouldered.
fn lowered(ready: HeldPose, blend: f32) -> HeldPose {
    HeldPose {
        down: ready.down * blend,
        back: ready.back * blend,
        side: ready.side * blend,
        pitch: ready.pitch * blend,
        yaw: ready.yaw * blend,
        roll: ready.roll * blend,
    }
}

/// The drawn view of a body looking `degrees` up.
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

/// Everything a body is drawn from: which body and stance, how the rifle hangs.
#[derive(Clone, Copy, Debug)]
struct Setup {
    stand: Stand,
    anchor: Anchor,
    /// How far from shouldered to low-ready the rifle is, 0 to 1.
    blend: f32,
    /// How far from the standing rifle place a low stance's rifle sits, 0 to 1.
    back: f32,
}

impl Setup {
    fn new(stand: Stand, anchor: Anchor, blend: f32) -> Self {
        Self {
            stand,
            anchor,
            blend,
            back: 1.0,
        }
    }
}

/// The nodes of `model` as `setup` draws them looking `degrees` up with `animator` under the body.
fn drawn_nodes_of(model: &Model, animator: &Animator, setup: Setup, degrees: f32) -> Vec<Affine3A> {
    let drawn = looking(degrees, Lean::default());
    let pose = setup.stand.rifle_at(setup.blend);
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
                place: LowPlace::at(stance, setup.back),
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

/// One arm as drawn: the shoulder, the elbow and the wrist in the body's frame, and the side of
/// the body it is on (+1 or -1 along X).
#[derive(Clone, Copy, Debug)]
struct DrawnArm {
    side: f32,
    shoulder: Vec3,
    elbow: Vec3,
    wrist: Vec3,
    /// The rest direction the arm closes toward.
    rest: crate::tuning::ElbowRest,
}

impl DrawnArm {
    /// How many degrees the elbow is from the closing limit about the shoulder-to-wrist line;
    /// `None` when the arm is so straight it has no side.
    fn degrees_from_limit(&self) -> Option<f32> {
        let along = (self.wrist - self.shoulder).try_normalize()?;
        let offset = square(self.elbow - self.shoulder, along);
        // The rule gives a side to any circle of 1 mm or more; below that the arm is straight.
        if offset.length() < 1e-3 {
            return None;
        }
        Some(
            offset
                .angle_between(carried_limit(self.rest, self.side, along))
                .to_degrees(),
        )
    }

    /// How far the elbow hangs under the shoulder-to-wrist line, in metres.
    fn hang(&self) -> f32 {
        let along = (self.wrist - self.shoulder).normalize();
        -square(self.elbow - self.shoulder, along).y
    }
}

/// Both arms of `model` in `nodes`, `[left, right]`.
fn drawn_arms(model: &Model, nodes: &[Affine3A], rest: crate::tuning::ElbowRest) -> [DrawnArm; 2] {
    let at = |which: Bone| Vec3::from(nodes[bone(model, which)].translation);
    let pelvis = at(Bone::Pelvis);
    let make = |(upper, lower, hand): (Bone, Bone, Bone)| {
        let shoulder = at(upper);
        DrawnArm {
            side: (shoulder.x - pelvis.x).signum(),
            shoulder,
            elbow: at(lower),
            wrist: at(hand),
            rest,
        }
    };
    [
        make((Bone::UpperArmL, Bone::LowerArmL, Bone::HandL)),
        make((Bone::UpperArmR, Bone::LowerArmR, Bone::HandR)),
    ]
}

#[track_caller]
fn assert_arms_hang_at_the_limit(arms: [DrawnArm; 2], what: &str) {
    assert_arms_hang_at_the_limit_by(arms, what, HANG);
}

/// Each arm's elbow is at its closing limit and hangs more than `least` under the line from
/// shoulder to hand.
#[track_caller]
fn assert_arms_hang_at_the_limit_by(arms: [DrawnArm; 2], what: &str, least: f32) {
    for (name, arm) in ["left", "right"].into_iter().zip(arms) {
        let Some(degrees) = arm.degrees_from_limit() else {
            panic!("{what}: the {name} arm is straight, the case has no side to test");
        };
        assert!(
            degrees <= LIMIT_TOLERANCE_DEGREES,
            "{what}: the {name} elbow is {degrees} degrees from its closing limit"
        );
        assert!(
            arm.hang() > least,
            "{what}: the {name} elbow hangs {} m under the line from shoulder to hand",
            arm.hang()
        );
    }
}

/// Each prone arm's elbow rests on the floor (its ball centre 5 cm up), or is at its closing limit
/// and not sunk into it.
#[track_caller]
fn assert_prone_arms_settle(arms: [DrawnArm; 2], what: &str) {
    for (name, arm) in ["left", "right"].into_iter().zip(arms) {
        assert!(
            arm.elbow.y >= ELBOW_BALL_RADIUS - 2e-3,
            "{what}: the {name} elbow is at {} m, sunk into the floor",
            arm.elbow.y
        );
        if (arm.elbow.y - ELBOW_BALL_RADIUS).abs() < 2e-3 {
            continue;
        }
        let Some(degrees) = arm.degrees_from_limit() else {
            panic!("{what}: the {name} arm is straight, the case has no side to test");
        };
        assert!(
            degrees <= LIMIT_TOLERANCE_DEGREES,
            "{what}: the {name} elbow is off the floor and {degrees} degrees from its closing \
             limit"
        );
    }
}

/// The arms of a body posed as `setup` says: a prone body rests or closes, any other closes.
#[track_caller]
fn assert_arms_settle(arms: [DrawnArm; 2], setup: Setup, what: &str) {
    match setup.stand {
        Stand::Prone => assert_prone_arms_settle(arms, what),
        _ => assert_arms_hang_at_the_limit(arms, what),
    }
}

#[test]
fn the_drawn_elbows_of_a_standing_and_a_crouched_body_close_to_the_rest_direction() {
    let full = load(BODY);
    let held = animator(&full);

    for stand in [Stand::Standing, Stand::Crouched] {
        for anchor in [Anchor::View, Anchor::Shoulder] {
            for degrees in [-30.0, 0.0, 30.0] {
                let setup = Setup::new(stand, anchor, 0.0);

                let nodes = drawn_nodes_of(&full, &held, setup, degrees);

                assert_arms_hang_at_the_limit(
                    drawn_arms(&full, &nodes, stand.elbow_rest()),
                    &format!("{stand:?}, {anchor:?}, looking {degrees} degrees up"),
                );
            }
        }
    }
}

/// A reload stage's clip played `tick` ticks over the upper body of the body's idle.
fn reloading_at(model: &Model, stage: Stage, tick: u32) -> Animator {
    let mut animator = animator(model);
    let ticks = NonZeroU32::new(48).expect("a stage runs for ticks");
    play_upper_body_action(model, &mut animator, reload_clip(stage), ticks);
    for _ in 0..tick {
        animator.advance(model, DT);
    }
    animator
}

#[test]
fn both_arms_have_an_elbow_direction_whenever_the_hands_have_targets() {
    let full = load(BODY);
    let idle = animator(&full);
    let mut walking = animator(&full);
    walking
        .base_mut()
        .play(&full, clip_name(HeldClip::Walk), Playback::Loop)
        .expect("the body walks");
    walking.advance(&full, 0.3);
    let still = StillHolds::load(&full);
    let mut cases: Vec<(String, Animator, Setup)> = Vec::new();
    for stand in [Stand::Standing, Stand::Crouched, Stand::Prone] {
        // A prone body hangs its rifle from the view, as the game draws it.
        let ready_from = if stand == Stand::Prone {
            Anchor::View
        } else {
            Anchor::Shoulder
        };
        cases.push((
            format!("{stand:?}"),
            idle.clone(),
            Setup::new(stand, Anchor::View, 0.0),
        ));
        cases.push((
            format!("{stand:?} at low-ready"),
            idle.clone(),
            Setup::new(stand, ready_from, 1.0),
        ));
        cases.push((
            format!("{stand:?} part way into a stance"),
            idle.clone(),
            Setup {
                back: 0.5,
                ..Setup::new(stand, Anchor::View, 0.0)
            },
        ));
        for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
            for tick in [12, 24, 36] {
                cases.push((
                    format!("{stand:?}, {} at tick {tick}", reload_clip(stage)),
                    reloading_at(&full, stage, tick),
                    Setup::new(stand, Anchor::View, 0.0),
                ));
            }
        }
    }

    for (what, animator, setup) in cases {
        let nodes = drawn_nodes_of(&full, &animator, setup, 10.0);

        let arms = drawn_arms(&full, &nodes, setup.stand.elbow_rest());
        assert_arms_settle(arms, setup, &what);
    }

    let drawn = looking(0.0, Lean::default());
    let pose = HeldPose::SHOULDERED;
    let hang = Hang {
        pose: &pose,
        anchor: Anchor::Shoulder,
        raised: 1.0,
        work: None,
    };
    let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);
    let enemy =
        drawn_nodes_anchored_with(&full, &walking, &drawn, tuning, None, (hang, Some(&still)));
    assert_arms_hang_at_the_limit(
        drawn_arms(&full, &enemy, SHIPPED_ELBOW_REST),
        "an enemy walking",
    );
}

#[test]
fn no_elbow_jumps_as_the_view_sweeps_from_88_down_to_88_up() {
    let full = load(BODY);
    let held = animator(&full);
    let blends = [0.0, 0.25, 0.5, 0.75, 1.0];
    let mut worst = 0.0_f32;

    for stand in [Stand::Standing, Stand::Crouched, Stand::Prone] {
        // A prone body hangs its rifle from the view, as the game draws it.
        let anchors = if stand == Stand::Prone {
            vec![Anchor::View]
        } else {
            vec![Anchor::View, Anchor::Shoulder]
        };
        for anchor in anchors {
            for blend in blends {
                let setup = Setup::new(stand, anchor, blend);
                let mut previous: Option<[DrawnArm; 2]> = None;
                let mut straight = 0_usize;
                for half_degrees in -176..=176 {
                    let degrees = half_degrees as f32 / 2.0;
                    let nodes = drawn_nodes_of(&full, &held, setup, degrees);
                    let arms = drawn_arms(&full, &nodes, stand.elbow_rest());

                    let what = format!("{setup:?}, looking {degrees} degrees up");
                    let floor = if stand == Stand::Prone {
                        ELBOW_BALL_RADIUS - 2e-3
                    } else {
                        0.0
                    };
                    for (name, arm) in ["left", "right"].into_iter().zip(arms) {
                        assert!(
                            arm.elbow.y >= floor,
                            "{what}: the {name} elbow is at {} m, sunk into the floor",
                            arm.elbow.y
                        );
                        // A straight arm has no side: the rule gives the rest direction and the
                        // engine keeps the clip's side, so only the steps below apply to it.
                        let Some(degrees_off) = arm.degrees_from_limit() else {
                            straight += 1;
                            continue;
                        };
                        let resting =
                            stand == Stand::Prone && (arm.elbow.y - ELBOW_BALL_RADIUS).abs() < 2e-3;
                        if resting {
                            continue;
                        }
                        assert!(
                            degrees_off <= LIMIT_TOLERANCE_DEGREES,
                            "{what}: the {name} elbow is {degrees_off} degrees from its closing \
                             limit"
                        );
                        if stand != Stand::Prone {
                            assert!(
                                arm.hang() > 0.0,
                                "{what}: the {name} elbow is not under the line from shoulder to \
                                 hand"
                            );
                        }
                    }
                    if let Some(before) = previous {
                        for (now, before) in arms.iter().zip(before) {
                            let moved = now.elbow.distance(before.elbow);
                            worst = worst.max(moved);
                            assert!(
                                moved <= 0.02,
                                "{setup:?}: an elbow moved {moved} m between {} and {degrees} \
                                 degrees up",
                                degrees - 0.5
                            );
                        }
                    }
                    previous = Some(arms);
                }
                assert!(
                    straight <= most_straight_steps(setup),
                    "{setup:?}: {straight} arm-steps had a straight arm, over the {} measured",
                    most_straight_steps(setup)
                );
            }
        }
    }

    assert!(worst > 0.0, "the sweep moved no elbow");
}

/// The most arm-steps (over the sweep's 353 half degrees) of a straight arm, measured on the
/// placeholder art: the left arm at the extreme pitches of a standing body carried from the view,
/// and of a crouched body carried from the shoulder, where the hand is out of reach of the clip's
/// target. Every other body, a prone one and a standing one with the rifle half lowered or lower
/// among them, never has one.
fn most_straight_steps(setup: Setup) -> usize {
    match (setup.stand, setup.anchor) {
        (Stand::Standing, Anchor::View) if setup.blend == 0.0 => 13,
        (Stand::Standing, Anchor::View) if setup.blend == 0.25 => 5,
        (Stand::Crouched, Anchor::Shoulder) => match setup.blend {
            0.0 => 14,
            0.25 => 15,
            0.5 => 17,
            0.75 => 20,
            _ => 23,
        },
        _ => 0,
    }
}

/// A first-person low body (`stand` crouched or prone, the prone one over the floor) with the rifle
/// `blend` of the way to low-ready, leaning `lean`, looking `degrees` up.
fn first_person_low(
    model: &Model,
    held: &Animator,
    stand: Stand,
    (blend, lean, degrees): (f32, Lean, f32),
) -> (FramePose, Drawn) {
    let stance = stand.low_stance().expect("a low body");
    let low = low_animator(model, stance);
    let body = LowBody {
        animator: &low,
        place: LowPlace::at(stance, 1.0),
    };
    let (eye, lift) = match stand {
        Stand::Prone => (0.35, SHIPPED_HELD_BODY.prone_lift),
        _ => (1.05, SHIPPED_HELD_BODY.crouch_lift),
    };
    let drawn = Drawn {
        eye: Vec3::new(0.0, eye, 0.0),
        hold: VerticalHold::Eye { lift },
        ..looking(degrees, lean)
    };
    let ground = Ground {
        root_y: None,
        ..stand.ground()
    };
    let pose = frame_pose_low_on(
        model,
        held,
        &body,
        &drawn,
        (&SHIPPED_HELD_BODY, &stance_lean(stand)),
        None,
        (&stand.rifle_at(blend), &ground),
    );
    (pose, drawn)
}

/// The lean tuning of the stance `stand` is settled in, as the game draws it.
fn stance_lean(stand: Stand) -> LeanTuning {
    let posture = match stand {
        Stand::Standing => Posture::Standing,
        Stand::Crouched => Posture::Crouched,
        Stand::Prone => Posture::Prone,
    };
    SHIPPED_LEAN.view_in(posture, posture, 1.0)
}

#[test]
fn no_arm_comes_into_the_camera_at_any_lean() {
    let model = load(crate::body::PLAYER_BODY);
    let held = animator(&model);
    let mut palette = Vec::new();
    let leans = [
        ("no lean", Lean::default()),
        (
            "left",
            Lean::default().step(Some(LeanSide::Left), LeanReach::FULL, 10.0, &SHIPPED_LEAN),
        ),
        (
            "right",
            Lean::default().step(Some(LeanSide::Right), LeanReach::FULL, 10.0, &SHIPPED_LEAN),
        ),
    ];

    for stand in [Stand::Crouched, Stand::Prone] {
        for (name, lean) in leans {
            for step in 0..=6 {
                let blend = step as f32 / 6.0;
                for degrees in -88..=88 {
                    let (pose, drawn) =
                        first_person_low(&model, &held, stand, (blend, lean, degrees as f32));
                    let forward = view_forward(drawn.yaw, drawn.pitch);
                    let view = View::new(drawn.eye, forward, drawn.lean.roll(&stance_lean(stand)));

                    let nearest = skin_in_view(&model, &pose, &view, &mut palette);

                    assert_eq!(
                        nearest, None,
                        "{stand:?}, lean {name}, rifle {blend} of the way to low-ready, looking \
                         {degrees} degrees up: skin nearer the eye than {SKIN_CLEARANCE} m"
                    );
                }
            }
        }
    }
}

#[test]
fn low_stance_check_passes_on_the_placeholder_body() {
    let held = held_models();

    let result = low_stance_check(&held);

    assert_eq!(result, Ok(()));
}

#[test]
fn a_skin_fault_names_the_lean_and_the_rifle_it_was_found_at() {
    let fault = LowStanceFault::TooClose {
        stance: "prone",
        pitch: -88,
        lean: -0.4,
        rifle: 0.75,
        bone: "lowerarm_r".to_owned(),
        distance: 0.02,
    };

    let message = fault.to_string();

    assert!(message.contains("prone"), "{message}");
    assert!(message.contains("-88 degrees"), "{message}");
    assert!(message.contains("lean -0.4"), "{message}");
    assert!(message.contains("rifle 0.75"), "{message}");
    assert!(message.contains("lowerarm_r"), "{message}");
}

// Properties of the rule, the cap and the height read.

/// A bent arm anywhere near the origin: its shoulder, its wrist and its bones, the hand at least
/// 2 cm short of the furthest and the closest it can be.
fn any_arm() -> impl Strategy<Value = (Vec3, Vec3, f32, f32)> {
    let point =
        (-1.0_f32..1.0, -1.0_f32..1.0, -1.0_f32..1.0).prop_map(|(x, y, z)| Vec3::new(x, y, z));
    let direction = point
        .clone()
        .prop_filter("a direction", |v| v.length() > 0.1)
        .prop_map(Vec3::normalize);
    (
        point,
        direction,
        0.15_f32..0.4,
        0.15_f32..0.4,
        0.0_f32..=1.0,
    )
        .prop_map(|(shoulder, direction, upper, fore, fraction)| {
            let (near, far) = ((upper - fore).abs() + 0.02, upper + fore - 0.02);
            let wrist = shoulder + direction * (near + fraction * (far - near));
            (shoulder, wrist, upper, fore)
        })
}

/// The side of the body an arm is on, +1 or -1.
fn any_side() -> impl Strategy<Value = f32> {
    prop_oneof![Just(1.0_f32), Just(-1.0_f32)]
}

/// Whether the rest direction leaves enough of itself square to the line for the arm to have a side.
fn has_a_side(rest: Vec3, along: Vec3) -> bool {
    square(rest, along).length() > 0.05 * rest.length()
}

/// The height of the highest point of the circle of an elbow, `radius` about `centre`, about `along`.
fn circle_top(centre: Vec3, radius: f32, along: Vec3) -> f32 {
    centre.y + radius * (1.0 - along.y * along.y).sqrt()
}

proptest! {
    #[test]
    fn an_elbow_is_never_below_a_surface_it_can_reach_or_else_it_is_at_the_top_of_its_circle(
        (shoulder, wrist, upper, fore) in any_arm(),
        side in any_side(),
        offset in -1.0_f32..1.0,
    ) {
        let rest = SHIPPED_ELBOW_REST.direction(side);
        let surface = shoulder.y + offset;
        let (centre, radius, along) = circle(shoulder, wrist, upper, fore);
        prop_assume!(has_a_side(rest, along));

        let direction = elbow_rest(shoulder, wrist, upper, fore, rest, Some(surface));

        let elbow = centre + direction.normalize() * radius;
        let top = circle_top(centre, radius, along);
        prop_assert!(
            elbow.y >= surface.min(top) - 1e-3,
            "the elbow is at {} m, the surface at {surface} m, the top of the circle at {top} m",
            elbow.y
        );
    }

    #[test]
    fn a_surface_that_stops_the_elbow_does_it_at_the_smaller_turn_that_rests_on_it(
        (shoulder, wrist, upper, fore) in any_arm(),
        side in any_side(),
        share in 0.0_f32..=1.0,
    ) {
        let rest = SHIPPED_ELBOW_REST.direction(side);
        let (centre, radius, along) = circle(shoulder, wrist, upper, fore);
        prop_assume!(has_a_side(rest, along));
        let limit = closing_limit(along, rest);
        let quarter = along.cross(limit);
        let height_at = |turn: f32| centre.y + radius * (limit.y * turn.cos() + quarter.y * turn.sin());
        // A surface between the closing limit's height and the top of the circle, 5 mm clear of both.
        let (lowest, highest) = (height_at(0.0) + 0.005, circle_top(centre, radius, along) - 0.005);
        prop_assume!(lowest < highest);
        let surface = lowest + share * (highest - lowest);

        let direction = elbow_rest(shoulder, wrist, upper, fore, rest, Some(surface));

        let turn = turn_between(shoulder, wrist, limit, direction);
        prop_assert!(
            (height_at(turn) - surface).abs() < 1e-3,
            "turned {} degrees the elbow is at {} m, the surface at {surface} m",
            turn.to_degrees(),
            height_at(turn)
        );
        let smaller = (turn.abs().to_degrees() - 1.0).floor() as i32;
        for degrees in 0..=smaller {
            for sign in [1.0_f32, -1.0] {
                let at = sign * (degrees as f32).to_radians();
                prop_assert!(
                    height_at(at) <= surface + 1e-4,
                    "{} degrees is a smaller turn than {} and is at {} m, over the surface at {surface} m",
                    sign * degrees as f32,
                    turn.to_degrees(),
                    height_at(at)
                );
            }
        }
    }

    #[test]
    fn mirroring_the_arm_and_its_rest_direction_mirrors_the_elbow_direction(
        (shoulder, wrist, upper, fore) in any_arm(),
        side in any_side(),
        surface in proptest::option::of(-1.0_f32..1.0),
    ) {
        let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
        let rest = SHIPPED_ELBOW_REST.direction(side);
        let (_, _, along) = circle(shoulder, wrist, upper, fore);
        prop_assume!(has_a_side(rest, along));
        let surface = surface.map(|offset| shoulder.y + offset);

        let plain = elbow_rest(shoulder, wrist, upper, fore, rest, surface);
        let mirrored = elbow_rest(mirror(shoulder), mirror(wrist), upper, fore, mirror(rest), surface);

        prop_assert!(
            mirrored.abs_diff_eq(mirror(plain), 1e-3),
            "{plain:?} mirrors to {:?}, not {mirrored:?}",
            mirror(plain)
        );
    }
}

/// `(reads, seconds)` for each frame of a run of the cap.
fn cap_frames() -> impl Strategy<Value = Vec<([Option<f32>; 2], f32)>> {
    let read = proptest::option::of(-1.0_f32..1.0);
    proptest::collection::vec((proptest::array::uniform2(read), 0.0_f32..=0.5), 1..60)
}

proptest! {
    #[test]
    fn the_cap_follows_a_rise_at_once_and_a_fall_no_faster_than_its_speed(frames in cap_frames()) {
        let mut cap = ElbowSurfaces::default();
        let mut before = [None; 2];

        for (reads, seconds) in frames {
            let shown = cap.advance(reads, seconds, SHIPPED_ELBOW_DROP_SPEED);

            for arm in 0..2 {
                if let Some(read) = reads[arm] {
                    prop_assert!(
                        shown[arm].is_some_and(|height| height >= read),
                        "arm {arm} shows {:?} under a read of {read}",
                        shown[arm]
                    );
                }
                if let (Some(before), Some(shown)) = (before[arm], shown[arm]) {
                    prop_assert!(
                        shown >= before - SHIPPED_ELBOW_DROP_SPEED * seconds - 1e-6,
                        "arm {arm} fell from {before} to {shown} in {seconds} s"
                    );
                    if reads[arm].is_none() {
                        prop_assert!(shown <= before, "arm {arm} rose from {before} to {shown} with no read");
                    }
                }
            }
            before = shown;
        }
    }

    #[test]
    fn after_a_reset_the_next_read_is_taken_whole(
        frames in cap_frames(),
        reads in proptest::array::uniform2(-1.0_f32..1.0),
        seconds in 0.0_f32..=0.5,
    ) {
        let mut cap = ElbowSurfaces::default();
        for (reads, seconds) in frames {
            cap.advance(reads, seconds, SHIPPED_ELBOW_DROP_SPEED);
        }

        cap.reset();
        let shown = cap.advance(reads.map(Some), seconds, SHIPPED_ELBOW_DROP_SPEED);

        prop_assert_eq!(shown, reads.map(Some));
    }
}

#[test]
fn a_lower_read_in_no_time_leaves_the_held_height() {
    let mut cap = ElbowSurfaces::default();
    cap.advance([Some(0.4), Some(0.4)], DT, SHIPPED_ELBOW_DROP_SPEED);

    let shown = cap.advance([Some(0.1), Some(0.1)], 0.0, SHIPPED_ELBOW_DROP_SPEED);

    assert_eq!(shown, [Some(0.4), Some(0.4)]);
}

#[test]
fn a_frame_hitch_drops_the_held_height_by_exactly_the_speed_over_the_hitch() {
    let mut cap = ElbowSurfaces::default();
    cap.advance([Some(1.0), Some(1.0)], DT, SHIPPED_ELBOW_DROP_SPEED);

    let shown = cap.advance([Some(-9.0), None], 5.0, SHIPPED_ELBOW_DROP_SPEED);

    let want = 1.0 - SHIPPED_ELBOW_DROP_SPEED * 5.0;
    for (arm, height) in shown.into_iter().enumerate() {
        let height = height.expect("a held height stays held");
        assert!(
            (height - want).abs() < 1e-5,
            "arm {arm} is at {height} m, expected {want} m"
        );
    }
}

#[test]
fn a_read_just_under_the_full_drop_is_a_surface_and_one_at_it_is_not() {
    let (from_y, max) = (1.5_f32, 1.0_f32);

    assert_eq!(
        surface_from_reach(from_y, max - 2e-4, max),
        Some(from_y - (max - 2e-4))
    );
    assert_eq!(surface_from_reach(from_y, max - 5e-5, max), None);
    assert_eq!(surface_from_reach(from_y, max, max), None);
}

#[test]
fn a_tiny_read_is_a_surface_and_a_nan_or_negative_one_is_not() {
    let (from_y, max) = (1.5_f32, 1.0_f32);

    assert_eq!(surface_from_reach(from_y, 1e-6, max), Some(from_y - 1e-6));
    assert_eq!(surface_from_reach(from_y, 0.0, max), None);
    assert_eq!(surface_from_reach(from_y, f32::NAN, max), None);
    assert_eq!(surface_from_reach(from_y, -0.1, max), None);
}

// The rest direction of a low body.

#[test]
fn a_drawn_low_body_closes_its_elbows_toward_the_rest_direction_its_place_carries() {
    let full = load(BODY);
    let held = animator(&full);
    let stance = low_stance_for(Posture::Crouched).expect("a crouched body has a stance");
    let low = low_animator(&full, stance);
    let drawn = looking(0.0, Lean::default());
    let pose = HeldPose::SHOULDERED;
    let hang = Hang {
        pose: &pose,
        anchor: Anchor::View,
        raised: 1.0,
        work: None,
    };
    let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);
    let splayed = crate::tuning::ElbowRest {
        outward: 0.45,
        down: 0.6,
        forward: 0.1,
        carries_side: true,
    };
    let draw = |elbow_rest| {
        let body = LowBody {
            animator: &low,
            place: LowPlace {
                elbow_rest,
                ..LowPlace::at(stance, 1.0)
            },
        };
        let nodes = drawn_nodes_low_anchored_on(
            &full,
            &held,
            &body,
            &drawn,
            tuning,
            (None, hang, &Ground::NONE),
        );
        drawn_arms(&full, &nodes, elbow_rest)
    };

    let shipped = draw(SHIPPED_ELBOW_REST);
    let other = draw(splayed);

    for (name, (plain, moved)) in ["left", "right"]
        .into_iter()
        .zip(shipped.into_iter().zip(other))
    {
        assert!(
            plain.elbow.distance(moved.elbow) > 0.02,
            "the {name} elbow did not move with the place's rest direction: {:?} and {:?}",
            plain.elbow,
            moved.elbow
        );
        let along = (moved.wrist - moved.shoulder).normalize();
        let offset = square(moved.elbow - moved.shoulder, along);
        let want = carried_limit(splayed, moved.side, along);
        assert!(
            offset.angle_between(want).to_degrees() <= LIMIT_TOLERANCE_DEGREES,
            "the {name} elbow is not at the place's closing limit"
        );
    }
}

// The wrist the directions are worked from.

/// `base` with the reload clip of `stage` played `tick` ticks over its upper body.
fn reloading_over(model: &Model, mut base: Animator, stage: Stage, tick: u32) -> Animator {
    let ticks = NonZeroU32::new(48).expect("a stage runs for ticks");
    play_upper_body_action(model, &mut base, reload_clip(stage), ticks);
    for _ in 0..tick {
        base.advance(model, DT);
    }
    base
}

#[test]
fn the_wrist_worked_from_a_target_is_the_solved_arms_wrist_wherever_the_target_is_in_reach() {
    let full = load(BODY);
    let mut bodies: Vec<(String, Animator)> = vec![("standing".into(), animator(&full))];
    for posture in [Posture::Crouched, Posture::Prone] {
        let stance = low_stance_for(posture).expect("a low posture has a stance");
        bodies.push((format!("{posture:?}"), low_animator(&full, stance)));
    }
    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        for tick in [0, 12, 24, 36] {
            bodies.push((
                format!("standing, {} at tick {tick}", reload_clip(stage)),
                reloading_over(&full, animator(&full), stage, tick),
            ));
            let stance = low_stance_for(Posture::Prone).expect("prone has a stance");
            bodies.push((
                format!("prone, {} at tick {tick}", reload_clip(stage)),
                reloading_over(&full, low_animator(&full, stance), stage, tick),
            ));
        }
    }
    let arms = arms(&full);
    let pelvis = bone(&full, Bone::Pelvis);
    let turns = [
        Quat::IDENTITY,
        Quat::from_rotation_x(0.35),
        Quat::from_rotation_y(-0.6),
        Quat::from_rotation_z(0.45),
    ];
    let steps = [-0.04_f32, 0.0, 0.04];
    let mut in_reach = 0;
    let mut out_of_reach = 0;

    for (what, body) in &bodies {
        let unsolved = body.pose(&full).nodes().to_vec();
        let natural = |arm: &Arm| {
            let (_, turn, place) = unsolved[arm.grip].to_scale_rotation_translation();
            (turn, place)
        };
        let target_at = |arm: &Arm, turn: Quat, delta: Vec3| {
            let (clip_turn, place) = natural(arm);
            let world = Affine3A::from_rotation_translation(turn * clip_turn, place + delta);
            HandTarget {
                anchor: pelvis,
                offset: unsolved[pelvis].inverse() * world,
            }
        };
        let untouched =
            [&arms.left, &arms.right].map(|arm| target_at(arm, Quat::IDENTITY, Vec3::ZERO));
        for (index, arm) in [&arms.left, &arms.right].into_iter().enumerate() {
            let at = |node: usize| Vec3::from(unsolved[node].translation);
            let (upper, fore) = (
                at(arm.upper).distance(at(arm.lower)),
                at(arm.lower).distance(at(arm.hand)),
            );
            for turn in turns {
                for (x, y, z) in steps
                    .into_iter()
                    .flat_map(|x| steps.into_iter().map(move |y| (x, y)))
                    .flat_map(|(x, y)| steps.into_iter().map(move |z| (x, y, z)))
                {
                    let mut targets = untouched;
                    targets[index] = target_at(arm, turn, Vec3::new(x, y, z));
                    let mut solved = body.clone();
                    solved.set_arms(Some(arms));
                    solved.set_hand_targets(Some(targets[0]), Some(targets[1]));
                    solved.set_hand_weight(1.0);
                    let solved_nodes = solved.pose(&full).nodes().to_vec();

                    let worked = wrist_on_target(&unsolved, arm, &targets[index]);

                    let span = worked.distance(at(arm.upper));
                    if span > upper + fore - 2e-3 || span < (upper - fore).abs() + 2e-3 {
                        out_of_reach += 1;
                        continue;
                    }
                    in_reach += 1;
                    let wrist = Vec3::from(solved_nodes[arm.hand].translation);
                    assert!(
                        worked.distance(wrist) < 1e-3,
                        "{what}, arm {index}, turn {turn:?}, delta {x} {y} {z}: the wrist worked \
                         out is {worked:?} but the solved arm's is {wrist:?}"
                    );
                }
            }
        }
    }

    assert!(in_reach > 1000, "only {in_reach} targets were in reach");
    assert!(out_of_reach > 0, "no target was out of reach");
}

/// The nodes of `model` as `setup` draws them looking `degrees` up and leaning `lean`.
fn drawn_nodes_leaning(
    model: &Model,
    animator: &Animator,
    setup: Setup,
    (degrees, lean): (f32, Lean),
) -> Vec<Affine3A> {
    let drawn = looking(degrees, lean);
    let pose = setup.stand.rifle_at(setup.blend);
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
                place: LowPlace::at(stance, setup.back),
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

#[test]
fn the_wrist_the_callers_work_the_rule_from_is_the_drawn_wrist_wherever_the_target_is_in_reach() {
    let full = load(BODY);
    let mut sources = vec![("idle".to_string(), animator(&full))];
    for stage in [Stage::Remove, Stage::Seat, Stage::Charge] {
        for tick in [12, 36] {
            sources.push((
                format!("{} at tick {tick}", reload_clip(stage)),
                reloading_at(&full, stage, tick),
            ));
        }
    }
    let leans = [
        Lean::default(),
        Lean::full(LeanSide::Left),
        Lean::full(LeanSide::Right),
    ];
    let hands = [bone(&full, Bone::HandL), bone(&full, Bone::HandR)];
    let mut compared_level = 0;
    let mut compared_leaned = 0;

    for (source, animator) in &sources {
        for stand in [Stand::Standing, Stand::Crouched, Stand::Prone] {
            let anchors = if stand == Stand::Prone {
                vec![Anchor::View]
            } else {
                vec![Anchor::View, Anchor::Shoulder]
            };
            for anchor in anchors {
                for blend in [0.0, 0.5, 1.0] {
                    for lean in leans {
                        for degrees in [-60.0, 0.0, 60.0] {
                            let setup = Setup::new(stand, anchor, blend);
                            let what = format!(
                                "{source}, {setup:?}, {lean:?}, looking {degrees} degrees up"
                            );

                            let nodes =
                                drawn_nodes_leaning(&full, animator, setup, (degrees, lean));

                            let arms = drawn_arms(&full, &nodes, stand.elbow_rest());
                            for (arm, hand) in arms.into_iter().zip(hands) {
                                let worked = super::elbow_rest::worked::latest(hand)
                                    .expect("the draw worked a wrist out");
                                let span = worked.distance(arm.shoulder);
                                let (upper, fore) = (
                                    arm.shoulder.distance(arm.elbow),
                                    arm.elbow.distance(arm.wrist),
                                );
                                if span > upper + fore - 2e-3 || span < (upper - fore).abs() + 2e-3
                                {
                                    continue;
                                }
                                assert!(
                                    worked.distance(arm.wrist) < 1e-3,
                                    "{what}: the wrist worked out is {worked:?} but the drawn \
                                     one is {:?}",
                                    arm.wrist
                                );
                                if lean == Lean::default() {
                                    compared_level += 1;
                                } else {
                                    compared_leaned += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    assert!(
        compared_level > 100,
        "only {compared_level} level arms compared"
    );
    assert!(
        compared_leaned > 200,
        "only {compared_leaned} leaned arms compared"
    );
}

#[test]
fn a_target_out_of_reach_gives_the_rest_direction_without_a_clamp() {
    let full = load(BODY);
    let held = animator(&full);
    let mut reaching = held.clone();
    let arms = arms(&full);
    let pelvis = bone(&full, Bone::Pelvis);
    let far = HandTarget {
        anchor: pelvis,
        offset: Affine3A::from_translation(Vec3::new(0.0, 3.0, 2.0)),
    };
    reaching.set_arms(Some(arms));
    reaching.set_hand_targets(Some(far), Some(far));
    reaching.set_hand_weight(1.0);
    let unsolved = held.pose(&full).nodes().to_vec();

    direct_elbows(
        &full,
        &mut reaching,
        &unsolved,
        Affine3A::IDENTITY,
        [None; 2],
        SHIPPED_ELBOW_REST,
    );

    let [left, right] = reaching.elbow_directions();
    let left_is_outward =
        unsolved[arms.left.upper].translation.x >= unsolved[arms.right.upper].translation.x;
    let outward = if left_is_outward { 1.0 } else { -1.0 };
    assert_eq!(left, Some(SHIPPED_ELBOW_REST.direction(outward)));
    assert_eq!(right, Some(SHIPPED_ELBOW_REST.direction(-outward)));
}

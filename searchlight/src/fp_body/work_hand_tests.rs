//! The left hand on the rifle while work runs: a reload's stages and the magazine check raise the
//! rifle, the hand reaches its work in every stance, the charge pulls the handle, and the hand
//! eases from work it lets go of to where it belongs without a jump.
//!
//! The placeholder body's clips do not move the hands, so these prove the rules: where the hand
//! sits on the rifle is the clip's own hold, except through the charge, which the hand moves to the
//! handle. `check_body` on the real art proves the reach and the clearance.

use std::num::NonZeroU32;
use std::sync::Arc;

use searchlight_rules::Stance as Posture;

use super::test_fixtures::{animator, held_models, model_from, node};
use super::*;
use crate::body::CHECK_CLIP;
use crate::held_pose_tests::on_screen;
use crate::input::SearchlightCommand;
use crate::sim::SearchlightSim;
use crate::test_support::{DT, long_floor, mag, measured_gaits, rifle_from, test_config};
use crate::tuning::{
    SHIPPED_BODY, SHIPPED_CARRY, SHIPPED_CHARGE_POSE, SHIPPED_HELD_BODY, SHIPPED_LEAN,
    SHIPPED_PRONE_CHARGE_POSE, SHIPPED_WORK_POSE, charge_pose_for, low_stance_for,
};

/// The ticks a reload's remove and seat stages run for in the frame tests, and the ticks of them
/// that are looked at.
const STAGE_TICKS: u32 = 48;
const STAGE_SEEN: [u32; 5] = [0, 12, 24, 36, 47];

/// The ticks the charge and the check run for, and the ticks of them looked at: the charge's are
/// the ones between 0.35 and 0.65 of it, where the hand is on the handle's path alone.
const WORK_TICKS: u32 = 40;
const CHARGE_SEEN: [u32; 5] = [14, 17, 20, 24, 26];
const CHECK_SEEN: [u32; 5] = [0, 10, 20, 30, 39];

/// The pitches, in degrees up, the hand must reach its work at: 75 down to 75 up.
const PITCHES: [f32; 11] = [
    -75.0, -60.0, -45.0, -30.0, -15.0, 0.0, 15.0, 30.0, 45.0, 60.0, 75.0,
];

/// How far the charge pulls the handle, in metres, and how far to the left of the handle the hand
/// starts and ends, in metres, in the rifle's frame.
const PULL: f32 = 0.063;
const OFF_TO_THE_LEFT: f32 = 0.08;

/// The ticks the hand takes to ease from work it let go of to where it belongs now.
const LET_GO_TICKS: u32 = 12;

/// The most the left hand may move on the rifle in one tick, in metres.
const HAND_STEP: f32 = 0.05;

/// The stances the work is drawn in.
#[derive(Clone, Copy, Debug)]
enum Stance {
    Standing,
    Crouched,
    Prone,
}

impl Stance {
    const ALL: [Self; 3] = [Self::Standing, Self::Crouched, Self::Prone];

    fn name(self) -> &'static str {
        match self {
            Self::Standing => "standing",
            Self::Crouched => "crouched",
            Self::Prone => "prone",
        }
    }

    fn posture(self) -> Posture {
        match self {
            Self::Standing => Posture::Standing,
            Self::Crouched => Posture::Crouched,
            Self::Prone => Posture::Prone,
        }
    }

    /// A view in this stance, turned and standing off the origin, `pitch_degrees` up: yaw and place
    /// differ from the body's own frame so a placement that ignores them is caught.
    fn view(self, pitch_degrees: f32) -> Drawn {
        let (eye, hold) = match self {
            Self::Standing => (SHIPPED_BODY.standing.eye_height, VerticalHold::Floor),
            Self::Crouched => (
                SHIPPED_BODY
                    .crouched
                    .expect("the shipped body crouches")
                    .eye_height,
                VerticalHold::Eye {
                    lift: SHIPPED_HELD_BODY.crouch_lift,
                },
            ),
            Self::Prone => (
                SHIPPED_BODY
                    .prone
                    .expect("the shipped body lies down")
                    .eye_height,
                VerticalHold::Eye {
                    lift: SHIPPED_HELD_BODY.prone_lift,
                },
            ),
        };
        Drawn {
            yaw: 0.5,
            pitch: pitch_degrees.to_radians(),
            eye: Vec3::new(1.0, eye, 2.0),
            feet: Vec3::new(1.0, 0.0, 2.0),
            lean: Lean::default(),
            hold,
        }
    }
}

/// The view's frame in the world, as the camera has it: X to the view's left, Y up, Z ahead, the
/// origin at the eye.
fn view_in_world(drawn: &Drawn) -> Affine3A {
    let right = Quat::from_rotation_y(drawn.yaw) * -Vec3::X;
    let forward = view_forward(drawn.yaw, drawn.pitch);
    let up = right.cross(forward);
    let (sin, cos) = drawn.lean.roll(&SHIPPED_LEAN).sin_cos();
    Affine3A::from_cols(
        (up * sin - right * cos).into(),
        (up * cos + right * sin).into(),
        forward.into(),
        drawn.eye.into(),
    )
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where the charge puts the left hand in the rifle's frame at `t` of the stage, and how much of
/// the way from the clip's hold it is: the design's table, each span smoothstepped.
fn charge_path(handle: Vec3, t: f32) -> (Vec3, f32) {
    let left = Vec3::X * OFF_TO_THE_LEFT;
    let back = -Vec3::Z * PULL;
    if t < 0.35 {
        let share = smooth(t / 0.35);
        (handle + left * (1.0 - share), share)
    } else if t < 0.5 {
        (handle + back * smooth((t - 0.35) / 0.15), 1.0)
    } else if t < 0.65 {
        (handle + back, 1.0)
    } else {
        let share = smooth((t - 0.65) / 0.35);
        (handle + back + left * share, 1.0 - share)
    }
}

/// A reload's stage `stage` at `elapsed` of its `ticks`.
fn stage(stage: Stage, elapsed: u32, ticks: u32) -> HandWork {
    HandWork::Reload(ReloadView {
        stage,
        elapsed,
        ticks,
    })
}

/// The work running at `elapsed`, and nothing let go of.
fn running(work: HandWork) -> LeftHandWork {
    LeftHandWork {
        now: Some(work),
        let_go: None,
    }
}

/// Every stage and the check, as (name, work) at each of the ticks looked at.
fn every_work() -> Vec<(&'static str, HandWork)> {
    let mut all = Vec::new();
    for elapsed in STAGE_SEEN {
        all.push(("remove", stage(Stage::Remove, elapsed, STAGE_TICKS)));
        all.push(("seat", stage(Stage::Seat, elapsed, STAGE_TICKS)));
    }
    for elapsed in CHARGE_SEEN {
        all.push(("charge", stage(Stage::Charge, elapsed, WORK_TICKS)));
    }
    for elapsed in CHECK_SEEN {
        all.push((
            "check",
            HandWork::Check(CheckView {
                elapsed,
                ticks: WORK_TICKS,
            }),
        ));
    }
    all
}

/// The rifle's pose for `work` in `stance`.
fn pose_for(work: HandWork, stance: Stance) -> HeldPose {
    match work {
        HandWork::Reload(ReloadView {
            stage: Stage::Charge,
            ..
        }) => charge_pose_for(stance.posture()),
        _ => SHIPPED_WORK_POSE,
    }
}

/// The models the work is drawn with, and the charging handle of the rifle.
struct Scene {
    held: HeldModels,
    handle: ChargeHandle,
}

impl Scene {
    fn load() -> Self {
        let held = held_models();
        let handle =
            ChargeHandle::load(&held).expect("the placeholder rifle has a charging handle");
        Self { held, handle }
    }

    fn body(&self) -> &Model {
        &self.held.body
    }

    fn rifle(&self) -> &Model {
        &self.held.rifle
    }

    /// The idle body with the clip of `work` playing over its upper body, as far as the work has
    /// run; the idle body alone for no work.
    fn animator_at(&self, work: Option<HandWork>) -> Animator {
        let mut body = animator(self.body());
        let Some(work) = work else {
            return body;
        };
        let (clip, elapsed, ticks) = match work {
            HandWork::Reload(view) => (reload_clip(view.stage), view.elapsed, view.ticks),
            HandWork::Check(view) => (CHECK_CLIP, view.elapsed, view.ticks),
        };
        let ticks = NonZeroU32::new(ticks).expect("a work runs for ticks");
        play_upper_body_action(self.body(), &mut body, clip, ticks);
        for _ in 0..elapsed {
            body.advance(self.body(), 1.0 / crate::TICK_HZ as f32);
        }
        body
    }

    /// The body in `stance` drawn at `drawn`, its arms on the rifle `held` holds, the clip of
    /// `animator` playing.
    fn frame(&self, stance: Stance, drawn: &Drawn, animator: &Animator, held: Held) -> FramePose {
        let posture = stance.posture();
        let lean = SHIPPED_LEAN.view_in(posture, posture, 1.0);
        let tuning = (&SHIPPED_HELD_BODY, &lean);
        match low_stance_for(posture) {
            None => frame_pose_held_with(self.body(), animator, drawn, tuning, None, held),
            Some(low_stance) => {
                let low = low_animator(self.body(), low_stance);
                let low_body = LowBody {
                    animator: &low,
                    place: LowPlace::at(low_stance, 1.0),
                };
                frame_pose_low(self.body(), animator, &low_body, drawn, tuning, None, held)
            }
        }
    }

    /// `work` drawn in `stance` looking `pitch` degrees up, the rifle in its pose for the work, as
    /// the game does.
    fn work_frame(&self, stance: Stance, pitch: f32, work: HandWork) -> FramePose {
        let hand = running(work);
        let pose = pose_for(work, stance);
        let held = Held {
            pose: &pose,
            work: Some((&hand, &self.handle)),
        };
        self.frame(
            stance,
            &stance.view(pitch),
            &self.animator_at(Some(work)),
            held,
        )
    }

    /// Where `hold_l` is in the rifle's own frame in `pose`.
    fn hand_in_rifle(&self, pose: &FramePose) -> Vec3 {
        let placed =
            rifle_transform(self.body(), pose, self.rifle()).expect("the rifle has grip_r");
        placed.inverse().transform_point3(
            pose.world(node(self.body(), LEFT_HAND.hold))
                .translation
                .into(),
        )
    }

    /// Where the clip of `animator` alone puts `hold_l` in the rifle's own frame: the left hold
    /// where the clip has it relative to the right one.
    fn clip_hand(&self, animator: &Animator) -> Vec3 {
        let clip = FramePose::standing(Affine3A::IDENTITY, &animator.pose(self.body()));
        self.hand_in_rifle(&clip)
    }

    /// Where the left hand belongs at `work`: the clip's hold, and through the charge the handle's
    /// path blended with it as the design says.
    fn hand_belongs(&self, work: HandWork) -> Vec3 {
        let clip = self.clip_hand(&self.animator_at(Some(work)));
        match work {
            HandWork::Reload(ReloadView {
                stage: Stage::Charge,
                elapsed,
                ticks,
            }) => {
                let (place, share) =
                    charge_path(self.handle.place(), elapsed as f32 / ticks as f32);
                clip + (place - clip) * share
            }
            _ => clip,
        }
    }
}

#[test]
fn the_handle_is_the_centre_of_its_mesh_not_its_origin() {
    let held = held_models();
    let node = held
        .rifle
        .node("charging_handle")
        .expect("the placeholder rifle has a charging handle node");
    assert!(
        Vec3::from(node.rest.translation).length() < 1e-4,
        "the node's origin is at the grip, so its translation says nothing: {:?}",
        node.rest.translation
    );

    let handle = ChargeHandle::load(&held).expect("the rifle has a charging handle");

    assert!(
        handle.place().distance(Vec3::new(0.0, 0.10, -0.02)) < 1e-4,
        "the handle is at {:?}, the centre of its box is (0, 0.10, -0.02)",
        handle.place()
    );
}

/// The placeholder rifle with the charging handle node changed by `edit`.
fn rifle_with_the_handle_edited(edit: impl FnOnce(&mut serde_json::Value)) -> HeldModels {
    let path = crate::assets_root().join(RIFLE);
    let bytes = std::fs::read(&path).expect("the placeholder rifle");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let at = gltf.node("charging_handle");
    edit(&mut gltf.json["nodes"][at]);
    HeldModels {
        rifle: Arc::new(model_from(&gltf.pack(), "rifle.glb")),
        ..held_models()
    }
}

#[test]
fn a_rifle_without_a_charging_handle_is_refused() {
    let unnamed = rifle_with_the_handle_edited(|handle| {
        handle["name"] = serde_json::json!("not_the_handle");
    });
    let meshless = rifle_with_the_handle_edited(|handle| {
        handle
            .as_object_mut()
            .expect("a node is an object")
            .remove("mesh");
    });

    for (what, held) in [("no node", unnamed), ("no mesh under it", meshless)] {
        let loaded = ChargeHandle::load(&held);
        assert_eq!(
            loaded.map(|handle| handle.place()),
            Err(MissingPoint {
                node: "charging_handle"
            }),
            "{what}: the handle loads"
        );
        assert!(
            matches!(
                held.check(),
                Err(BodyError::NoPoint {
                    file: RIFLE,
                    point: "charging_handle"
                })
            ),
            "{what}: the models are not refused at launch: {:?}",
            held.check()
        );
    }
    assert!(held_models().check().is_ok(), "the shipped models pass");
}

#[test]
fn the_charge_takes_the_hand_to_the_handle_and_pulls_it_back() {
    let scene = Scene::load();
    let handle = scene.handle.place();

    for elapsed in CHARGE_SEEN {
        let work = stage(Stage::Charge, elapsed, WORK_TICKS);
        let pose = scene.work_frame(Stance::Standing, 0.0, work);

        let hand = scene.hand_in_rifle(&pose);

        let (place, share) = charge_path(handle, elapsed as f32 / WORK_TICKS as f32);
        assert_eq!(share, 1.0, "tick {elapsed} is on the handle's path alone");
        assert!(
            hand.distance(place) <= GRIP_TOLERANCE,
            "tick {elapsed}: the hand is at {hand:?} on the rifle, the handle's path has {place:?}"
        );
    }
    let at = |elapsed| {
        let pose = scene.work_frame(
            Stance::Standing,
            0.0,
            stage(Stage::Charge, elapsed, WORK_TICKS),
        );
        scene.hand_in_rifle(&pose)
    };
    let (on_the_handle, half_way, pulled) = (at(14), at(17), at(20));
    assert!(
        on_the_handle.distance(handle) <= GRIP_TOLERANCE,
        "at 0.35 of the charge the hand is {} m off the handle",
        on_the_handle.distance(handle)
    );
    assert!(
        (on_the_handle.z - pulled.z - PULL).abs() <= GRIP_TOLERANCE,
        "the hand pulls the handle back {} m, not {PULL}",
        on_the_handle.z - pulled.z
    );
    assert!(
        half_way.z < on_the_handle.z && half_way.z > pulled.z,
        "half way through the pull the hand is at {half_way:?}, not between {on_the_handle:?} and \
         {pulled:?}"
    );
    for (name, elapsed) in [("start", 0), ("end", WORK_TICKS - 1)] {
        let work = stage(Stage::Charge, elapsed, WORK_TICKS);
        let hand = scene.hand_in_rifle(&scene.work_frame(Stance::Standing, 0.0, work));
        let clip = scene.clip_hand(&scene.animator_at(Some(work)));
        assert!(
            hand.distance(clip) <= GRIP_TOLERANCE + 0.01,
            "the {name} of the charge: the hand is {} m from the clip's hold",
            hand.distance(clip)
        );
    }
}

#[test]
fn the_hand_and_the_handle_are_on_screen_through_the_pull() {
    let scene = Scene::load();

    for stance in Stance::ALL {
        for elapsed in (14..=26).step_by(2) {
            let work = stage(Stage::Charge, elapsed, WORK_TICKS);
            let drawn = stance.view(0.0);
            let pose = scene.work_frame(stance, 0.0, work);
            let placed = rifle_transform(scene.body(), &pose, scene.rifle()).expect("grip_r");
            let view = view_in_world(&drawn).inverse();
            let hand = view.transform_point3(
                pose.world(node(scene.body(), LEFT_HAND.hold))
                    .translation
                    .into(),
            );
            let handle = view.transform_point3(placed.transform_point3(scene.handle.place()));

            for (what, point) in [("hand", hand), ("handle", handle)] {
                let (x, y) = on_screen(point);
                assert!(
                    point.z > 0.0 && x.abs() <= 1.0 && y.abs() <= 1.0,
                    "{} tick {elapsed}: the {what} is at {point:?} in the view, off screen at ({x}, {y})",
                    stance.name()
                );
            }
            assert!(
                hand.distance(handle) <= PULL + GRIP_TOLERANCE,
                "{} tick {elapsed}: the hand is {} m from the handle, not on it",
                stance.name(),
                hand.distance(handle)
            );
        }
    }
}

#[test]
fn the_left_hand_reaches_its_work_in_every_stance() {
    let scene = Scene::load();

    for stance in Stance::ALL {
        for (name, work) in every_work() {
            let want = scene.hand_belongs(work);
            for pitch in PITCHES {
                let pose = scene.work_frame(stance, pitch, work);

                let hand = scene.hand_in_rifle(&pose);

                assert!(
                    hand.distance(want) <= GRIP_TOLERANCE,
                    "{} {name} {work:?}, looking {pitch} degrees up: the hand is at {hand:?} on the \
                     rifle, {} m short of where the work puts it, {want:?}",
                    stance.name(),
                    hand.distance(want)
                );
            }
        }
    }
}

#[test]
fn the_observer_draws_the_same_hand_on_the_charge() {
    let scene = Scene::load();
    let tuning = (&SHIPPED_HELD_BODY, &SHIPPED_LEAN);

    for elapsed in CHARGE_SEEN {
        let work = stage(Stage::Charge, elapsed, WORK_TICKS);
        let hand = running(work);
        let pose = SHIPPED_CHARGE_POSE;
        let hang = Hang {
            pose: &pose,
            anchor: Anchor::Shoulder,
            raised: 1.0,
            work: Some((&hand, &scene.handle)),
        };

        let nodes = drawn_nodes_anchored(
            scene.body(),
            &scene.animator_at(Some(work)),
            &Stance::Standing.view(0.0),
            tuning,
            None,
            hang,
        );

        let from_outside = FramePose::from_nodes(Affine3A::IDENTITY, nodes);
        let hand = scene.hand_in_rifle(&from_outside);
        let want = scene.hand_belongs(work);
        assert!(
            hand.distance(want) <= GRIP_TOLERANCE,
            "tick {elapsed}: seen from outside the hand is at {hand:?} on the rifle, first person \
             has {want:?}"
        );
    }
}

#[test]
fn a_cut_reload_eases_the_hand_back_to_the_handguard() {
    let scene = Scene::load();
    let let_go = stage(Stage::Charge, 20, WORK_TICKS);
    let from = scene.hand_belongs(let_go);
    let to = scene.clip_hand(&scene.animator_at(None));
    assert!(
        from.distance(to) > 0.3,
        "the handle and the handguard are {} m apart: too near to tell an ease",
        from.distance(to)
    );
    let mut before = None;

    for since in 0..=LET_GO_TICKS + 2 {
        let work = LeftHandWork {
            now: None,
            let_go: Some((let_go, since)),
        };
        let pose = SHIPPED_CHARGE_POSE.toward(HeldPose::SHOULDERED, smooth(since as f32 / 9.0));
        let held = Held {
            pose: &pose,
            work: Some((&work, &scene.handle)),
        };

        let frame = scene.frame(
            Stance::Standing,
            &Stance::Standing.view(0.0),
            &scene.animator_at(None),
            held,
        );

        let hand = scene.hand_in_rifle(&frame);
        let want = from + (to - from) * smooth(since as f32 / LET_GO_TICKS as f32);
        assert!(
            hand.distance(want) <= GRIP_TOLERANCE,
            "{since} ticks after the cut: the hand is at {hand:?} on the rifle, the ease has {want:?}"
        );
        if let Some(before) = before {
            let moved = hand.distance(before);
            assert!(
                moved <= from.distance(to) * 1.5 / LET_GO_TICKS as f32 + GRIP_TOLERANCE,
                "{since} ticks after the cut: the hand jumped {moved} m in a tick"
            );
        }
        before = Some(hand);
    }
}

/// A sim with the player's body, the rifle empty and one full magazine in the rig, each stage and
/// the check long enough to see, on shipped crouch and prone legs, settled.
fn player_sim(rounds: u32, spares: Vec<Magazine>) -> SearchlightSim {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.remove_ticks = 16;
    config.seat_ticks = 8;
    config.charge_ticks = 48;
    config.check_ticks = 24;
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    config.rifle_carry = SHIPPED_CARRY;
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(&model), measured_gaits(&model));
    for _ in 0..30 {
        sim.tick(&idle(), DT);
    }
    sim
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn load(name: &str) -> Model {
    super::test_fixtures::load(name)
}

/// The sim's player lying down and come to rest.
fn lie_down(sim: &mut SearchlightSim) {
    sim.tick(
        &SearchlightCommand {
            prone: true,
            ..idle()
        },
        DT,
    );
    for _ in 0..120 {
        sim.tick(&idle(), DT);
    }
    assert_eq!(sim.drawn_posture(), Posture::Prone, "the player lay down");
}

/// Where the sim's view is, looking level, as a frame draws it.
fn drawn_from(sim: &SearchlightSim) -> Drawn {
    let state = sim.player();
    Drawn {
        yaw: state.yaw + 0.5,
        pitch: 0.0,
        eye: sim.player_eye(),
        feet: crate::sim::feet_of(sim.character_body(), &state),
        lean: Lean::default(),
        hold: sim.vertical_hold(),
    }
}

impl Scene {
    /// The first-person body as a frame draws it from the sim's state: the rifle's pose, the left
    /// hand's work, the low body while a low stance is drawn.
    fn frame_from(&self, sim: &SearchlightSim, drawn: &Drawn) -> FramePose {
        let animator = sim.player_animator().expect("the sim has a player body");
        let pose = sim.held_pose();
        let hand = sim.hand_work();
        let held = Held {
            pose: &pose,
            work: Some((&hand, &self.handle)),
        };
        let lean = sim.lean_view_tuning();
        let tuning = (sim.held_body_tuning(), &lean);
        match sim.player_low_animator() {
            Some(low_animator) => {
                let low = LowBody {
                    animator: low_animator,
                    place: sim.low_place().expect("a low stance is drawn"),
                };
                frame_pose_low(self.body(), animator, &low, drawn, tuning, None, held)
            }
            None => frame_pose_held_with(self.body(), animator, drawn, tuning, None, held),
        }
    }

    /// The lowest point of the magazine drawn in `pose`, or `None` when none is drawn.
    fn lowest_magazine(&self, sim: &SearchlightSim, pose: &FramePose) -> Option<f32> {
        let grab = GrabOffset::load(&self.held).expect("the models have their points");
        let rifle_root = rifle_transform(self.body(), pose, self.rifle()).expect("grip_r");
        let place = match (sim.reload_view(), sim.check_view()) {
            (view, None) => magazine_place(&self.held, &grab, pose, view, true, rifle_root),
            (_, check) => check_magazine_place(&self.held, &grab, pose, check, true, rifle_root),
        }
        .expect("the models have their points")?;
        let magazine = &self.held.magazine;
        Some(
            magazine
                .placements(place)
                .flat_map(|(mesh, placed)| {
                    magazine.meshes()[mesh]
                        .mesh
                        .positions()
                        .iter()
                        .map(move |point| placed.transform_point3(Vec3::from(*point)).y)
                })
                .fold(f32::INFINITY, f32::min),
        )
    }
}

#[test]
fn a_raised_prone_reload_stays_above_the_floor() {
    let scene = Scene::load();
    let mut sim = player_sim(0, vec![mag(30, 30)]);
    lie_down(&mut sim);
    let mut seen = Vec::new();

    sim.tick(
        &SearchlightCommand {
            reload: true,
            ..idle()
        },
        DT,
    );
    while sim.is_reloading() {
        let drawn = drawn_from(&sim);
        let pose = scene.frame_from(&sim, &drawn);
        let what = format!("{:?}", sim.reload_view());
        let hand = pose.world(node(scene.body(), LEFT_HAND.hold)).translation.y;
        assert!(
            hand >= drawn.feet.y,
            "{what}: the hand is at {hand} m, under the floor at {} m",
            drawn.feet.y
        );
        if let Some(lowest) = scene.lowest_magazine(&sim, &pose) {
            assert!(
                lowest >= drawn.feet.y,
                "{what}: the magazine reaches {lowest} m, under the floor at {} m",
                drawn.feet.y
            );
        }
        seen.push((sim.reload_view().map(|view| view.stage), sim.held_pose()));
        sim.tick(&idle(), DT);
    }

    seen.dedup();
    for (wanted, pose) in [
        (Stage::Remove, SHIPPED_WORK_POSE),
        (Stage::Seat, SHIPPED_WORK_POSE),
        (Stage::Charge, SHIPPED_PRONE_CHARGE_POSE),
    ] {
        assert!(
            seen.iter()
                .any(|(stage, held)| *stage == Some(wanted) && *held == pose),
            "the prone rifle was never raised to its pose for {wanted:?}: {seen:?}"
        );
    }
}

/// The ticks, counted from the reload's first, at which a stance change starts in the jump tests:
/// one every 6 ticks across the reload.
fn stance_change_starts() -> impl Iterator<Item = usize> {
    (0..40).step_by(6)
}

/// Runs a reload of an empty rifle on `sim` with `change` pressed `start` ticks in, and the hand's
/// place on the rifle after every tick until 15 ticks after the reload, the tick before it first,
/// with the rifle's pose after each of them.
fn hand_through_a_reload(
    scene: &Scene,
    sim: &mut SearchlightSim,
    change: SearchlightCommand,
    start: usize,
) -> (Vec<Vec3>, Vec<HeldPose>) {
    let hand_now = |sim: &SearchlightSim| {
        let pose = scene.frame_from(sim, &drawn_from(sim));
        scene.hand_in_rifle(&pose)
    };
    let mut hands = vec![hand_now(sim)];
    let mut poses = Vec::new();
    let mut ticks_after = 0;
    let mut index = 0;
    while ticks_after < 15 {
        let mut command = if index == start { change } else { idle() };
        command.reload = index == 0;
        sim.tick(&command, DT);
        hands.push(hand_now(sim));
        poses.push(sim.held_pose());
        index += 1;
        if !sim.is_reloading() && index > 1 {
            ticks_after += 1;
        }
        assert!(index < 200, "the reload never ends");
    }
    (hands, poses)
}

#[test]
fn going_prone_or_standing_up_mid_reload_does_not_jump_the_hand() {
    let scene = Scene::load();
    let go_prone = SearchlightCommand {
        prone: true,
        ..idle()
    };
    let stand_up = SearchlightCommand {
        crouch: true,
        ..idle()
    };

    for (what, lying, change) in [
        ("going prone", false, go_prone),
        ("standing up", true, stand_up),
    ] {
        for start in stance_change_starts() {
            let mut sim = player_sim(0, vec![mag(30, 30)]);
            if lying {
                lie_down(&mut sim);
            }

            let (hands, poses) = hand_through_a_reload(&scene, &mut sim, change, start);

            assert!(
                poses.contains(&SHIPPED_WORK_POSE),
                "{what} started {start} ticks into the reload: the rifle was never raised to the \
                 work pose"
            );
            for (tick, pair) in hands.windows(2).enumerate() {
                assert!(
                    pair[0].distance(pair[1]) <= HAND_STEP,
                    "{what} started {start} ticks into the reload: the hand moved {} m on the \
                     rifle on tick {tick}",
                    pair[0].distance(pair[1])
                );
            }
        }
    }
}

#[test]
fn a_stage_change_does_not_jump_the_hand() {
    let scene = Scene::load();
    let handle = scene.handle.place();
    // An empty rifle runs remove, seat and charge; a loaded one only remove and seat, so its seat
    // ends with no charge after it.
    for (what, rounds, spares, charges) in [
        ("seat to charge", 0, vec![mag(30, 30)], true),
        ("seat with no charge", 5, vec![mag(30, 30)], false),
    ] {
        let mut sim = player_sim(rounds, spares);
        let mut hands = vec![scene.hand_in_rifle(&scene.frame_from(&sim, &drawn_from(&sim)))];
        let mut on_the_handle = false;
        sim.tick(
            &SearchlightCommand {
                reload: true,
                ..idle()
            },
            DT,
        );
        for _ in 0..120 {
            let pose = scene.frame_from(&sim, &drawn_from(&sim));
            let hand = scene.hand_in_rifle(&pose);
            hands.push(hand);
            if let Some(ReloadView {
                stage: Stage::Charge,
                elapsed,
                ticks,
            }) = sim.reload_view()
            {
                let (place, share) = charge_path(handle, elapsed as f32 / ticks as f32);
                if share == 1.0 {
                    on_the_handle = true;
                    assert!(
                        hand.distance(place) <= GRIP_TOLERANCE,
                        "{what}, charge tick {elapsed}: the hand is at {hand:?} on the rifle, the \
                         handle's path has {place:?}"
                    );
                }
            }
            sim.tick(&idle(), DT);
        }

        for (tick, pair) in hands.windows(2).enumerate() {
            assert!(
                pair[0].distance(pair[1]) <= HAND_STEP,
                "{what}: the hand moved {} m on the rifle on tick {tick}",
                pair[0].distance(pair[1])
            );
        }
        assert_eq!(on_the_handle, charges, "{what}: the charge ran or not");
    }
}

/// Poses the work check refuses on the placeholder's reach alone: a rifle a metre under the eye.
const OUT_OF_REACH: HeldPose = HeldPose {
    down: 1.0,
    back: 0.0,
    side: 0.0,
    pitch: 0.0,
    yaw: 0.0,
    roll: 0.0,
};

#[test]
fn a_work_pose_out_of_reach_is_refused() {
    let held = held_models();
    let far = WorkPoses {
        work: OUT_OF_REACH,
        charge: OUT_OF_REACH,
        prone_charge: OUT_OF_REACH,
    };

    let refused = work_pose_check(&held, &far);

    let Err(WorkFault::HandShort {
        stance,
        work,
        pitch,
        distance,
        ..
    }) = refused
    else {
        panic!("a rifle a metre out of reach passes the check, or fails it otherwise: {refused:?}");
    };
    assert_eq!((stance, work, pitch), ("standing", "remove", -75));
    assert!(
        distance > GRIP_TOLERANCE,
        "the hand is {distance} m short, within {GRIP_TOLERANCE} m"
    );
    let message = refused.expect_err("refused").to_string();
    for named in ["standing", "remove", "-75"] {
        assert!(message.contains(named), "{message} does not name {named}");
    }
    let shipped = work_pose_check(&held, &WorkPoses::SHIPPED);
    assert!(
        !matches!(shipped, Err(WorkFault::HandShort { .. })),
        "the shipped poses reach their work on the placeholder: {shipped:?}"
    );
}

/// Only the reach of [`work_pose_check`].
const REACH_ONLY: WorkParts = WorkParts {
    reach: true,
    clearance: false,
    floor: false,
    wrist: false,
};

/// Only the prone floor of [`work_pose_check`].
const FLOOR_ONLY: WorkParts = WorkParts {
    reach: false,
    clearance: false,
    floor: true,
    wrist: false,
};

/// Only the wrist of [`work_pose_check`].
const WRIST_ONLY: WorkParts = WorkParts {
    reach: false,
    clearance: false,
    floor: false,
    wrist: true,
};

#[test]
fn the_shipped_poses_reach_their_work_on_the_placeholder_at_every_sampled_moment() {
    let held = held_models();

    let reach = work_pose_check_of(&held, &WorkPoses::SHIPPED, REACH_ONLY);

    assert_eq!(reach, Ok(()));
}

#[test]
fn a_prone_pose_pushed_under_the_floor_is_refused() {
    let held = held_models();
    let sunk = HeldPose {
        down: 0.4,
        ..SHIPPED_WORK_POSE
    };
    let poses = WorkPoses {
        work: sunk,
        charge: sunk,
        prone_charge: sunk,
    };

    let shipped = work_pose_check_at(&held, &WorkPoses::SHIPPED, FLOOR_ONLY, &[0]);
    let refused = work_pose_check_at(&held, &poses, FLOOR_ONLY, &[0]);

    assert_eq!(
        shipped,
        Ok(()),
        "the shipped poses are under the floor at a level view"
    );
    let Err(WorkFault::UnderFloor {
        stance,
        part,
        under,
        pitch,
        ..
    }) = refused
    else {
        panic!("a rifle 40 cm down passes the floor check, or fails it otherwise: {refused:?}");
    };
    assert_eq!((stance, pitch), ("prone", 0));
    assert!(["hand", "magazine"].contains(&part), "{part}");
    assert!(under > 0.0, "{under}");
    let message = refused.expect_err("refused").to_string();
    for named in ["prone", "under the floor"] {
        assert!(message.contains(named), "{message} does not name {named}");
    }
}

#[test]
fn a_pose_that_bends_the_left_wrist_at_a_level_view_is_refused() {
    // The placeholder's hold points are not at hand length, so the rule never acts on it and the
    // check never looks at its wrists; the fixture's are.
    let held = HeldModels {
        body: Arc::new(super::test_fixtures::body_with_holds_at_hand_length(
            PLAYER_BODY,
        )),
        ..held_models()
    };

    let with_the_rule = work_pose_check_of(&held, &WorkPoses::SHIPPED, WRIST_ONLY);
    let refused =
        super::wrist_bend::without(|| work_pose_check_of(&held, &WorkPoses::SHIPPED, WRIST_ONLY));

    assert_eq!(with_the_rule, Ok(()), "the rule leaves the wrist bent");
    let Err(WorkFault::WristBent { work, degrees, .. }) = refused else {
        panic!("a wrist bent with no rule passes the check, or fails it otherwise: {refused:?}");
    };
    assert!(degrees > 16.0, "{degrees}");
    let message = refused.expect_err("refused").to_string();
    for named in ["wrist", "standing", work] {
        assert!(message.contains(named), "{message} does not name {named}");
    }
}

#[test]
fn a_reload_cut_and_started_again_within_the_let_go_does_not_jump_the_hand() {
    let scene = Scene::load();
    let pull = SearchlightCommand {
        fire: true,
        ..idle()
    };
    let reload = SearchlightCommand {
        reload: true,
        ..idle()
    };
    for (cut_at, restart_at) in [(3_usize, 6_usize), (10, 12), (20, 24), (30, 33)] {
        let mut sim = player_sim(5, vec![mag(30, 30)]);
        let hand_now =
            |sim: &SearchlightSim| scene.hand_in_rifle(&scene.frame_from(sim, &drawn_from(sim)));
        let mut hands = vec![hand_now(&sim)];
        let mut ticks_of_let_go = Vec::new();

        for index in 0..160 {
            let command = match index {
                0 => reload,
                at if at == cut_at => pull,
                at if at == restart_at => reload,
                _ => idle(),
            };
            sim.tick(&command, DT);
            hands.push(hand_now(&sim));
            ticks_of_let_go.push(sim.hand_work().let_go.map(|(_, since)| since));
        }

        for (tick, pair) in hands.windows(2).enumerate() {
            assert!(
                pair[0].distance(pair[1]) <= HAND_STEP,
                "cut on {cut_at}, started again on {restart_at}: the hand moved {} m on the \
                 rifle on tick {tick}",
                pair[0].distance(pair[1])
            );
        }
        assert!(
            ticks_of_let_go[cut_at].is_some(),
            "cut on {cut_at}: the work was not let go of"
        );
        let mut last = None;
        for (tick, since) in ticks_of_let_go.iter().enumerate().skip(cut_at) {
            if let (Some(last), Some(since)) = (last, since) {
                assert!(
                    *since == last + 1 || *since == 0,
                    "cut on {cut_at}, started again on {restart_at}, tick {tick}: the ticks \
                     since went from {last} to {since}"
                );
            }
            last = *since;
        }
        assert_eq!(
            ticks_of_let_go.last(),
            Some(&None),
            "cut on {cut_at}, started again on {restart_at}: a let-go work is left over"
        );
    }
}

#[test]
fn going_prone_at_any_tick_of_the_charge_keeps_the_hand_and_magazine_above_the_floor() {
    let scene = Scene::load();
    let go_prone = SearchlightCommand {
        prone: true,
        ..idle()
    };
    let charge_starts = 16 + 8;
    for start in charge_starts..charge_starts + 48 {
        let mut sim = player_sim(0, vec![mag(30, 30)]);
        let mut index = 0;
        let mut floor_checks = 0;
        while index < 200 {
            let mut command = if index == start { go_prone } else { idle() };
            command.reload = index == 0;
            sim.tick(&command, DT);
            index += 1;
            if index > 1 && !sim.is_reloading() {
                break;
            }
            let drawn = drawn_from(&sim);
            let pose = scene.frame_from(&sim, &drawn);
            let hand = pose.world(node(scene.body(), LEFT_HAND.hold)).translation.y;
            assert!(
                hand >= drawn.feet.y,
                "going prone on tick {start}, tick {index}: the hand is at {hand} m, under the \
                 floor at {} m",
                drawn.feet.y
            );
            if let Some(lowest) = scene.lowest_magazine(&sim, &pose) {
                assert!(
                    lowest >= drawn.feet.y,
                    "going prone on tick {start}, tick {index}: the magazine reaches {lowest} m, \
                     under the floor at {} m",
                    drawn.feet.y
                );
            }
            floor_checks += 1;
        }
        assert!(
            floor_checks > 60,
            "going prone on tick {start}: the reload ran only {floor_checks} ticks"
        );
    }
}

#[test]
fn a_very_short_charge_draws_a_finite_hand_on_the_path_through_and_past_its_end() {
    let scene = Scene::load();
    let ticks = 6;

    for stance in Stance::ALL {
        for elapsed in 0..=ticks + 2 {
            let work = stage(Stage::Charge, elapsed, ticks);
            let pose = scene.work_frame(stance, 0.0, work);

            let hand = scene.hand_in_rifle(&pose);

            assert!(
                hand.is_finite(),
                "{} tick {elapsed} of {ticks}: the hand is at {hand:?}",
                stance.name()
            );
            let want = scene.hand_belongs(work);
            assert!(
                hand.distance(want) <= GRIP_TOLERANCE,
                "{} tick {elapsed} of {ticks}: the hand is at {hand:?} on the rifle, the path \
                 has {want:?}",
                stance.name()
            );
            assert!(
                pose.nodes().iter().all(Affine3A::is_finite),
                "{} tick {elapsed} of {ticks}: a node is not finite",
                stance.name()
            );
        }
    }
}

#[test]
fn a_reload_of_a_very_short_charge_keeps_the_hand_finite_every_tick() {
    let scene = Scene::load();
    let mut config = test_config(rifle_from(mag(30, 0)), vec![mag(30, 30)]);
    config.remove_ticks = 8;
    config.seat_ticks = 8;
    config.charge_ticks = 6;
    config.rifle_carry = SHIPPED_CARRY;
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(&model), measured_gaits(&model));
    for _ in 0..30 {
        sim.tick(&idle(), DT);
    }
    let mut charged = 0;

    sim.tick(
        &SearchlightCommand {
            reload: true,
            ..idle()
        },
        DT,
    );
    for _ in 0..60 {
        let hand = scene.hand_in_rifle(&scene.frame_from(&sim, &drawn_from(&sim)));
        assert!(hand.is_finite(), "the hand is at {hand:?}");
        if sim
            .reload_view()
            .is_some_and(|view| view.stage == Stage::Charge)
        {
            charged += 1;
        }
        sim.tick(&idle(), DT);
    }

    assert!(charged >= 5, "the charge ran {charged} ticks");
}

#[test]
fn the_work_check_times_are_the_ones_the_shipped_weapons_run_for() {
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content folder");
    let items =
        moho_core::content::load_kind::<searchlight_rules::prelude::ItemDef>(&roots, "items")
            .expect("the shipped items.toml loads");

    for (id, times) in ["rifle", "pistol", "smg"].iter().zip(SHIPPED_WORK_TIMES) {
        let searchlight_rules::prelude::ItemKind::Weapon(weapon) = &items
            .require(id)
            .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
            .kind
        else {
            panic!("{id} is not a weapon");
        };
        assert_eq!(
            (times.remove, times.seat, times.charge, times.check),
            (
                weapon.remove_ticks,
                weapon.seat_ticks,
                weapon.charge_ticks,
                weapon.check_ticks
            ),
            "the work check's times for the {id}"
        );
    }
}

/// A sim with the player's body whose reload stages and check run for `times`, with the shipped
/// carry, settled with the rifle shouldered.
fn timed_sim(times: (u32, u32, u32, u32), rounds: u32, spares: Vec<Magazine>) -> SearchlightSim {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.remove_ticks = times.0;
    config.seat_ticks = times.1;
    config.charge_ticks = times.2;
    config.check_ticks = times.3;
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = 42;
    config.rifle_carry = SHIPPED_CARRY;
    let model = Arc::new(load(PLAYER_BODY));
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
        .with_player_body(Arc::clone(&model), measured_gaits(&model));
    for _ in 0..30 {
        sim.tick(&idle(), DT);
    }
    sim
}

#[test]
fn the_held_pose_is_the_one_the_work_check_poses_at_every_tick_of_a_reload_and_a_check() {
    for (name, times) in ["rifle", "pistol", "smg"].iter().zip(SHIPPED_WORK_TIMES) {
        for prone in [false, true] {
            for checking in [false, true] {
                let timing = (times.remove, times.seat, times.charge, times.check);
                let mut sim = if checking {
                    timed_sim(timing, 30, vec![])
                } else {
                    timed_sim(timing, 0, vec![mag(30, 30)])
                };
                if prone {
                    lie_down(&mut sim);
                }
                let mut compared = 0;
                for index in 0..400 {
                    let command = SearchlightCommand {
                        reload: !checking && index == 0,
                        check: checking && index == 0,
                        ..idle()
                    };
                    sim.tick(&command, DT);
                    let work = match (sim.reload_view(), sim.check_view()) {
                        (Some(view), _) => HandWork::Reload(view),
                        (None, Some(view)) => HandWork::Check(view),
                        (None, None) if index > 0 => break,
                        (None, None) => continue,
                    };
                    let before = match work {
                        HandWork::Reload(view) => match view.stage {
                            Stage::Remove => 0,
                            Stage::Seat => times.remove,
                            Stage::Charge => times.remove + times.seat,
                        },
                        HandWork::Check(_) => 0,
                    };
                    let moment = WorkMoment {
                        work,
                        before,
                        settled: false,
                    };
                    let want = crate::held_pose_tests::fields(&work_rifle_pose(
                        &WorkPoses::SHIPPED,
                        &moment,
                        prone,
                    ));
                    let got = crate::held_pose_tests::fields(&sim.held_pose());
                    for field in 0..6 {
                        assert!(
                            (got[field] - want[field]).abs() < 1e-5,
                            "{name}, prone {prone}, check {checking}, {work:?}: field {field} \
                             is {} in the sim and {} in the check (sim {got:?}, check {want:?})",
                            got[field],
                            want[field]
                        );
                    }
                    compared += 1;
                }
                assert!(
                    compared > 40,
                    "{name}, prone {prone}, check {checking}: {compared}"
                );
            }
        }
    }
}

#[test]
fn the_held_pose_at_low_ready_is_the_one_the_work_check_poses_with_the_carry_down() {
    for (name, times) in ["rifle", "pistol", "smg"].iter().zip(SHIPPED_WORK_TIMES) {
        for prone in [false, true] {
            for checking in [false, true] {
                let timing = (times.remove, times.seat, times.charge, times.check);
                let mut sim = if checking {
                    timed_sim(timing, 30, vec![])
                } else {
                    timed_sim(timing, 0, vec![mag(30, 30)])
                };
                if prone {
                    lie_down(&mut sim);
                }
                sim.tick(
                    &SearchlightCommand {
                        low_ready: Some(CarryRequest::Lower),
                        ..idle()
                    },
                    DT,
                );
                for _ in 0..60 {
                    sim.tick(&idle(), DT);
                }
                assert_eq!(sim.carry_pose(), CarryPose::LowReady);
                let mut compared = 0;
                for index in 0..400 {
                    let command = SearchlightCommand {
                        reload: !checking && index == 0,
                        check: checking && index == 0,
                        ..idle()
                    };
                    sim.tick(&command, DT);
                    let work = match (sim.reload_view(), sim.check_view()) {
                        (Some(view), _) => HandWork::Reload(view),
                        (None, Some(view)) => HandWork::Check(view),
                        (None, None) if index > 0 => break,
                        (None, None) => continue,
                    };
                    let before = match work {
                        HandWork::Reload(view) => match view.stage {
                            Stage::Remove => 0,
                            Stage::Seat => times.remove,
                            Stage::Charge => times.remove + times.seat,
                        },
                        HandWork::Check(_) => 0,
                    };
                    let moment = WorkMoment {
                        work,
                        before,
                        settled: false,
                    };
                    let want = crate::held_pose_tests::fields(&work_rifle_pose_carried(
                        &WorkPoses::SHIPPED,
                        &moment,
                        prone,
                        true,
                    ));
                    let got = crate::held_pose_tests::fields(&sim.held_pose());
                    for field in 0..6 {
                        assert!(
                            (got[field] - want[field]).abs() < 1e-5,
                            "{name}, prone {prone}, check {checking}, {work:?}: field {field} \
                             is {} in the sim and {} in the check (sim {got:?}, check {want:?})",
                            got[field],
                            want[field]
                        );
                    }
                    compared += 1;
                }
                assert!(
                    compared > 40,
                    "{name}, prone {prone}, check {checking}: {compared}"
                );
            }
        }
    }
}

#[test]
fn the_work_check_poses_only_what_the_game_draws() {
    for times in SHIPPED_WORK_TIMES {
        let cases = times.moments();

        for case in &cases {
            let (elapsed, _) = super::checks::work_progress(case.moment.work);
            let charge = matches!(
                case.moment.work,
                HandWork::Reload(ReloadView {
                    stage: Stage::Charge,
                    ..
                })
            );
            let checks_it = matches!(case.moment.work, HandWork::Check(_)) || charge;
            if case.moment.settled {
                assert!(
                    elapsed >= SHIPPED_CARRY.raise_ticks,
                    "{:?} is posed settled before the rifle is up",
                    case.moment.work
                );
            }
            assert!(
                !case.carry_down || checks_it,
                "{:?} is posed at low-ready",
                case.moment.work
            );
            let seat_end = HandWork::Reload(ReloadView {
                stage: Stage::Seat,
                elapsed: times.seat - 1,
                ticks: times.seat,
            });
            let expected = (charge && !case.moment.settled && elapsed < LET_GO_TICKS)
                .then_some((seat_end, elapsed));
            assert_eq!(case.let_go, expected, "{:?}", case.moment.work);
        }

        for wanted in [false, true] {
            assert!(
                cases.iter().any(|case| case.carry_down == wanted
                    && matches!(case.moment.work, HandWork::Check(_))),
                "the check is never posed with the carry down: {wanted}"
            );
            assert!(
                cases
                    .iter()
                    .any(|case| case.carry_down == wanted && case.let_go.is_some()),
                "the charge's first ticks are never posed with the carry down: {wanted}"
            );
        }
    }
}

#[test]
fn the_prone_floor_is_checked_at_a_level_view_only() {
    let held = held_models();
    let sunk = HeldPose {
        down: 0.4,
        ..SHIPPED_WORK_POSE
    };
    let poses = WorkPoses {
        work: sunk,
        charge: sunk,
        prone_charge: sunk,
    };

    let level = work_pose_check_at(&held, &poses, FLOOR_ONLY, &[0]);
    let looking_up = work_pose_check_at(&held, &poses, FLOOR_ONLY, &[-30, 30, 75]);

    assert!(
        matches!(level, Err(WorkFault::UnderFloor { pitch: 0, .. })),
        "{level:?}"
    );
    assert_eq!(looking_up, Ok(()));
}

#[test]
fn the_place_the_check_measures_the_hand_against_eases_from_the_work_let_go_of() {
    let scene = Scene::load();
    let idle_body = animator(scene.body());
    let gone = stage(Stage::Charge, 24, 48);
    let now = stage(Stage::Remove, 0, 48);
    let from = scene.hand_belongs(gone);
    let to = scene.hand_belongs(now);
    assert!(
        from.distance(to) > 0.02,
        "the let-go and the current places are {} m apart: the test cannot tell them apart",
        from.distance(to)
    );
    let belongs = |since: u32| {
        let left = LeftHandWork {
            now: Some(now),
            let_go: Some((gone, since)),
        };
        super::work_hand::hand_belongs(scene.body(), &idle_body, &scene.handle, &left)
    };

    let at_the_start = belongs(0);
    let half_way = belongs(LET_GO_TICKS / 2);
    let at_the_end = belongs(LET_GO_TICKS);

    assert!(
        at_the_start.distance(from) < 1e-4,
        "at 0 ticks the hand is at {at_the_start}, not where the let-go work had it at {from}"
    );
    assert!(
        at_the_end.distance(to) < 1e-4,
        "at {LET_GO_TICKS} ticks the hand is at {at_the_end}, not at its place now at {to}"
    );
    assert!(
        half_way.distance((from + to) / 2.0) < 1e-3,
        "half way the hand is at {half_way}, not eased to {}",
        (from + to) / 2.0
    );
}

#[test]
fn the_prone_charge_sits_two_centimetres_to_the_right() {
    assert_eq!(SHIPPED_PRONE_CHARGE_POSE.side, -0.02);
}

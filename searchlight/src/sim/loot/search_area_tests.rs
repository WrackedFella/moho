//! A fallen body is searched wherever along its length the player looks, within the search reach.

use glam::{Affine3A, Quat};
use moho_level::Model;
use moho_level::humanoid::{Bone, Humanoid};

use super::super::test_fixtures::*;
use super::super::*;
use crate::test_support::{DT, arena_with, enemy_body_model, measured_gaits};

/// The bones the eleven lines of a body run between: spine, both arms, both legs.
const LINES: [(Bone, Bone); 11] = [
    (Bone::Pelvis, Bone::Spine),
    (Bone::Spine, Bone::Neck),
    (Bone::Neck, Bone::Head),
    (Bone::UpperArmL, Bone::LowerArmL),
    (Bone::LowerArmL, Bone::HandL),
    (Bone::UpperArmR, Bone::LowerArmR),
    (Bone::LowerArmR, Bone::HandR),
    (Bone::ThighL, Bone::CalfL),
    (Bone::CalfL, Bone::FootL),
    (Bone::ThighR, Bone::CalfR),
    (Bone::CalfR, Bone::FootR),
];

/// The parts the search prompt must show for: head, chest, hips, each foot and each hand.
const PARTS: [(&str, Bone); 7] = [
    ("head", Bone::Head),
    ("chest", Bone::Spine),
    ("hips", Bone::Pelvis),
    ("left foot", Bone::FootL),
    ("right foot", Bone::FootR),
    ("left hand", Bone::HandL),
    ("right hand", Bone::HandR),
];

/// Where enemies face when they stand still: +Z, so a body falls back towards -Z.
const FACING_Z: Vec3 = Vec3::new(0.0, 0.0, 10.0);

/// A sim whose enemies are drawn as the placeholder body, and whose tuning is the shipped search
/// reach and radius.
struct Scene {
    sim: SearchlightSim,
    model: Arc<Model>,
    humanoid: Humanoid,
}

impl Scene {
    /// The player at the origin facing +Z, one standing enemy at each of `enemies` facing `route`,
    /// and a wall for each of `boxes`.
    fn new(boxes: &[(Vec3, Vec3)], enemies: &[Vec3], route: Vec3) -> Scene {
        let mut config = loot_config(two_magazines());
        config.search_reach = crate::tuning::SEARCH_REACH;
        config.body_radius = crate::tuning::BODY_RADIUS;
        let model = enemy_body_model();
        let arena = arena_with(boxes, Vec3::ZERO, enemies, &[route]);
        let mut sim = SearchlightSim::start(arena, config)
            .with_enemy_body(Arc::clone(&model), measured_gaits(&model));
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        let humanoid = Humanoid::of(&model).expect("the placeholder body is humanoid");
        Scene {
            sim,
            model,
            humanoid,
        }
    }

    /// Kills enemy `index` and ticks `ticks` more times, so its body has fallen that long.
    fn kill_and_wait(&mut self, index: usize, ticks: usize) {
        self.sim.kill_enemy(index);
        self.sim.tick(&idle(), DT);
        hold(&mut self.sim, &idle(), ticks);
        self.sim.drain_feedback();
    }

    /// Kills the enemies `indices` and waits until their bodies have finished falling.
    fn kill_and_settle(&mut self, indices: &[usize]) {
        for &index in indices {
            self.sim.kill_enemy(index);
        }
        for _ in 0..600 {
            self.sim.tick(&idle(), DT);
            let settled = indices.iter().all(|&index| {
                let animator = self.body(index).animator.as_ref();
                animator
                    .expect("a body plays its death")
                    .base()
                    .is_finished(&self.model)
            });
            if settled {
                break;
            }
        }
        self.sim.drain_feedback();
    }

    fn body(&self, index: usize) -> &DeadBody {
        &self.sim.bodies()[&number(index)]
    }

    /// Where `bone` of body `index` is drawn once the sim has ticked `ahead` more times.
    fn bone_after(&self, index: usize, bone: Bone, ahead: usize) -> Vec3 {
        let dead = self.body(index);
        let mut animator = dead
            .animator
            .clone()
            .expect("a body has the animator it is drawn by");
        for _ in 0..ahead {
            animator.advance(&self.model, DT);
        }
        let pose = animator.pose(&self.model);
        let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(dead.yaw), dead.point);
        Vec3::from((root * self.humanoid.bone(&pose, bone)).translation)
    }

    /// Where `bone` of body `index` is drawn now.
    fn bone(&self, index: usize, bone: Bone) -> Vec3 {
        self.bone_after(index, bone, 0)
    }

    /// The eleven lines body `index` is drawn along now.
    fn lines(&self, index: usize) -> Vec<(Vec3, Vec3)> {
        LINES
            .iter()
            .map(|&(from, to)| (self.bone(index, from), self.bone(index, to)))
            .collect()
    }

    /// Turns the view onto the drawn position of `bone` of body `index` in one tick, and leaves the
    /// sim after that tick.
    fn look_at_bone(&mut self, index: usize, bone: Bone) {
        let target = self.bone_after(index, bone, 1);
        self.look_at(target);
    }

    /// Turns the view onto `target` in one tick.
    fn look_at(&mut self, target: Vec3) {
        let state = self.sim.player();
        let offset = target - self.sim.player_eye();
        let yaw = offset.x.atan2(offset.z);
        let pitch = offset.y.atan2(offset.x.hypot(offset.z));
        self.sim
            .tick(&turning(yaw - state.yaw, pitch - state.pitch), DT);
        self.sim.drain_feedback();
    }

    /// How far the nearest point of body `index`'s lines is from the eye.
    fn reach_needed(&self, index: usize) -> f32 {
        let eye = self.sim.player_eye();
        self.lines(index)
            .into_iter()
            .map(|(from, to)| distance_to_line(eye, from, to))
            .fold(f32::INFINITY, f32::min)
    }
}

fn number(index: usize) -> u16 {
    u16::try_from(index).expect("a test has few enemies")
}

/// The distance from `point` to the nearest point of the line from `from` to `to`.
fn distance_to_line(point: Vec3, from: Vec3, to: Vec3) -> f32 {
    let line = to - from;
    let along = ((point - from).dot(line) / line.length_squared()).clamp(0.0, 1.0);
    point.distance(from + line * along)
}

/// The distance from `point` to the nearest of `lines`.
fn distance_to_lines(point: Vec3, lines: &[(Vec3, Vec3)]) -> f32 {
    lines
        .iter()
        .map(|&(from, to)| distance_to_line(point, from, to))
        .fold(f32::INFINITY, f32::min)
}

/// How near the look must pass to a line, at the most, for the scenes below to put a body in
/// view: the skin is never more than 0.29 m from the nearest line.
const NEAR: f32 = 0.3;

/// The closest the look, as far as the search reach, comes to the lines of body `index`.
fn look_clearance(scene: &Scene, index: usize) -> f32 {
    let reach = crate::tuning::SEARCH_REACH;
    let (eye, forward, _) = scene
        .sim
        .use_ray(reach)
        .expect("the player is alive, so the view has a ray");
    let lines = scene.lines(index);
    (0..=250_i16)
        .map(|step| distance_to_lines(eye + forward * (reach * f32::from(step) / 250.0), &lines))
        .fold(f32::INFINITY, f32::min)
}

/// Floor points `away` metres (to within 2 cm) from the nearest line of body 0 and within the
/// search reach: the one furthest past the head, the one furthest past the feet and the one
/// furthest to a side.
fn floor_points_out(scene: &Scene, away: f32) -> [(&'static str, Vec3); 3] {
    let lines = scene.lines(0);
    let eye = scene.sim.player_eye();
    let mut along = scene.bone(0, Bone::Head) - scene.bone(0, Bone::FootL);
    along.y = 0.0;
    let along = along.normalize();
    let across = Vec3::new(along.z, 0.0, -along.x);
    let middle = scene.bone(0, Bone::Pelvis);
    let mut candidates = Vec::new();
    for i in -100_i16..=100 {
        for j in -100_i16..=100 {
            let point = Vec3::new(f32::from(i) * 0.02, 0.0, f32::from(j) * 0.02);
            let gap = distance_to_lines(point, &lines);
            let reachable = point.distance(eye) <= crate::tuning::SEARCH_REACH;
            if reachable && (away..away + 0.02).contains(&gap) {
                candidates.push(point);
            }
        }
    }
    let furthest = |key: &dyn Fn(Vec3) -> f32| {
        candidates
            .iter()
            .copied()
            .max_by(|a, b| key(*a).total_cmp(&key(*b)))
            .expect("the floor that far from the body has points within reach")
    };
    [
        ("past the head", furthest(&|p| (p - middle).dot(along))),
        ("past the feet", furthest(&|p| -(p - middle).dot(along))),
        ("beside it", furthest(&|p| (p - middle).dot(across).abs())),
    ]
}

/// Enemy 0 standing 1.5 m ahead of the player, who faces +Z, so that its body falls back towards
/// the player with every part within the reach of the eye.
const AHEAD: Vec3 = BODY_AT;

#[test]
fn looking_at_any_part_of_a_fallen_body_offers_the_search() {
    let mut scene = Scene::new(&[], &[AHEAD], FACING_Z);
    scene.kill_and_settle(&[0]);
    let mut blind = Vec::new();

    for (name, bone) in PARTS {
        scene.look_at_bone(0, bone);

        if scene.sim.body_in_view() != Some(0) {
            blind.push(name);
        }
    }

    assert!(
        blind.is_empty(),
        "the search prompt does not show for the {blind:?} of the body"
    );
}

/// The places on the floor `away` metres from body 0's nearest line where the search prompt shows,
/// with the player standing over the middle of the body.
fn floor_that_prompts(away: f32) -> Vec<&'static str> {
    let mut scene = Scene::new(&[], &[Vec3::new(0.0, 0.0, 0.5)], FACING_Z);
    scene.kill_and_settle(&[0]);
    let mut prompting = Vec::new();

    for (name, point) in floor_points_out(&scene, away) {
        scene.look_at(point);
        assert!(
            look_clearance(&scene, 0) >= NEAR,
            "the look at the floor {name} at {point:?} runs {} m from the body, a setup the \
             prompt is right to show for",
            look_clearance(&scene, 0)
        );

        if scene.sim.body_in_view().is_some() {
            prompting.push(name);
        }
    }
    prompting
}

#[test]
fn the_floor_a_metre_from_every_part_offers_nothing() {
    let prompting = floor_that_prompts(1.0);

    assert!(
        prompting.is_empty(),
        "the search prompt shows for the bare floor a metre from the body, {prompting:?}"
    );
}

#[test]
fn the_floor_seventy_centimetres_from_every_part_offers_nothing() {
    let prompting = floor_that_prompts(0.7);

    assert!(
        prompting.is_empty(),
        "the search prompt shows for the bare floor 0.7 m from the body, {prompting:?}"
    );
}

#[test]
fn a_falling_body_is_searched_where_it_is_drawn() {
    let mut scene = Scene::new(&[], &[AHEAD], FACING_Z);
    scene.kill_and_wait(0, 30);
    let animator = scene.body(0).animator.as_ref().expect("a body plays");
    assert!(
        !animator.base().is_finished(&scene.model),
        "the body is still falling"
    );
    let mut blind = Vec::new();

    for (name, bone) in [
        ("head", Bone::Head),
        ("hips", Bone::Pelvis),
        ("left foot", Bone::FootL),
    ] {
        scene.look_at_bone(0, bone);

        if scene.sim.body_in_view() != Some(0) {
            blind.push(name);
        }
    }

    assert!(
        blind.is_empty(),
        "the search prompt does not show for the {blind:?} of the falling body"
    );
}

#[test]
fn a_body_that_faced_another_way_is_searched_along_its_length() {
    // Faces +X towards its route, so that it falls with its head to -X.
    let mut scene = Scene::new(&[], &[Vec3::new(1.2, 0.0, 0.6)], Vec3::new(10.0, 0.0, 0.6));
    scene.kill_and_settle(&[0]);
    assert!(
        (scene.body(0).yaw - std::f32::consts::FRAC_PI_2).abs() < 0.01,
        "the enemy faced {}",
        scene.body(0).yaw
    );
    let mut blind = Vec::new();

    for (name, bone) in PARTS {
        scene.look_at_bone(0, bone);

        if scene.sim.body_in_view() != Some(0) {
            blind.push(name);
        }
    }

    assert!(
        blind.is_empty(),
        "the search prompt does not show for the {blind:?} of the turned body"
    );
}

#[test]
fn a_body_opened_from_its_head_end_stays_in_reach() {
    let mut scene = Scene::new(&[], &[Vec3::new(0.0, 0.0, 2.6)], FACING_Z);
    scene.kill_and_settle(&[0]);
    let reach = crate::tuning::SEARCH_REACH;
    assert!(
        scene.body(0).point.distance(scene.sim.player_eye()) > reach,
        "the death point is within reach"
    );
    assert!(
        scene.reach_needed(0) <= reach,
        "the head end is beyond reach too"
    );

    scene.look_at_bone(0, Bone::Head);
    scene.sim.tick(&using(), DT);
    let opened = opened(&scene.sim.drain_feedback());
    scene.sim.tick(&idle(), DT);

    assert!(opened, "the press at the head end opened nothing");
    assert_eq!(scene.sim.looting(), Some(0));
    assert_eq!(scene.sim.looted_in_reach(), Some(0));
    assert!(!scene.sim.looted_out_of_reach());
}

#[test]
fn a_body_whose_nearest_part_is_beyond_reach_is_not_in_view() {
    let reach = crate::tuning::SEARCH_REACH;
    let mut beyond = Scene::new(&[], &[Vec3::new(0.0, 0.0, 3.2)], FACING_Z);
    let mut within = Scene::new(&[], &[Vec3::new(0.0, 0.0, 3.0)], FACING_Z);
    beyond.kill_and_settle(&[0]);
    within.kill_and_settle(&[0]);
    assert!(
        beyond.reach_needed(0) > reach,
        "the head is {} m away",
        beyond.reach_needed(0)
    );
    assert!(
        within.reach_needed(0) <= reach,
        "the head is {} m away",
        within.reach_needed(0)
    );

    beyond.look_at_bone(0, Bone::Head);
    within.look_at_bone(0, Bone::Head);

    assert_eq!(beyond.sim.body_in_view(), None);
    assert_eq!(within.sim.body_in_view(), Some(0));
}

#[test]
fn a_wall_in_front_of_the_body_hides_it() {
    let wall = (Vec3::new(-3.0, 0.0, 0.6), Vec3::new(3.0, 3.0, 0.7));
    let mut scene = Scene::new(&[wall], &[AHEAD], FACING_Z);
    scene.kill_and_settle(&[0]);

    scene.look_at_bone(0, Bone::FootL);
    let behind_the_wall = scene.sim.body_in_view();
    scene.look_at_bone(0, Bone::Head);
    let before_the_wall = scene.sim.body_in_view();

    assert_eq!(
        behind_the_wall, None,
        "the wall is between the eye and the feet"
    );
    assert_eq!(
        before_the_wall,
        Some(0),
        "the head lies in front of the wall"
    );
}

#[test]
fn the_body_the_look_reaches_first_is_the_one_searched() {
    // Enemy 0 lies further off, beyond the feet of enemy 1.
    let mut scene = Scene::new(
        &[],
        &[Vec3::new(0.0, 0.0, 2.8), Vec3::new(0.0, 0.0, 0.9)],
        FACING_Z,
    );
    scene.kill_and_settle(&[0, 1]);

    scene.look_at_bone(0, Bone::Head);

    assert!(
        look_clearance(&scene, 0) < NEAR && look_clearance(&scene, 1) < NEAR,
        "the look does not pass both bodies: {} and {} m",
        look_clearance(&scene, 0),
        look_clearance(&scene, 1)
    );
    assert_eq!(scene.sim.body_in_view(), Some(1));
}

/// How far along the look, cut at the first thing the world strikes, each of the lines of body
/// `index` that it passes within [`NEAR`] of is met, and how far along the nearest line of all is.
/// Found by walking the look in 5 mm steps.
struct LookProfile {
    /// Where the look first comes within [`NEAR`] of any line, if it does.
    first_near: Option<f32>,
    /// Where the look is closest to the line it passes nearest.
    nearest_at: f32,
    /// How close the look comes to that line.
    nearest_gap: f32,
}

fn look_profile(scene: &Scene, index: usize) -> LookProfile {
    let reach = crate::tuning::SEARCH_REACH;
    let (eye, forward, strike) = scene
        .sim
        .use_ray(reach)
        .expect("the player is alive, so the view has a ray");
    let seen = strike.map_or(reach, |strike| strike.distance.min(reach));
    let steps = 500_i16;
    let mut profile = LookProfile {
        first_near: None,
        nearest_at: 0.0,
        nearest_gap: f32::INFINITY,
    };
    for (from, to) in scene.lines(index) {
        let mut line_best = (f32::INFINITY, 0.0);
        for step in 0..=steps {
            let along = seen * f32::from(step) / f32::from(steps);
            let gap = distance_to_line(eye + forward * along, from, to);
            if gap < line_best.0 {
                line_best = (gap, along);
            }
        }
        if line_best.0 <= NEAR {
            let first = profile
                .first_near
                .map_or(line_best.1, |at| at.min(line_best.1));
            profile.first_near = Some(first);
        }
        if line_best.0 < profile.nearest_gap {
            profile.nearest_gap = line_best.0;
            profile.nearest_at = line_best.1;
        }
    }
    profile
}

impl Scene {
    /// Lies the player down and waits for the view to settle at the prone eye.
    fn lie_down(&mut self) {
        let press = SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        };
        self.sim.tick(&press, DT);
        hold(&mut self.sim, &idle(), 10);
        self.sim.drain_feedback();
    }

    /// Turns the view to `yaw` and `pitch`, in as many ticks as a prone player's turn rate takes.
    fn look_along(&mut self, yaw: f32, pitch: f32) {
        for _ in 0..200 {
            let state = self.sim.player();
            let (turn, tilt) = (yaw - state.yaw, pitch - state.pitch);
            if turn.abs() < 1e-4 && tilt.abs() < 1e-4 {
                break;
            }
            self.sim.tick(&turning(turn, tilt), DT);
        }
        self.sim.drain_feedback();
    }
}

#[test]
fn the_body_the_look_enters_first_wins_over_one_whose_nearest_line_is_nearer() {
    // A prone player looks along the floor. The look comes within reach of body 0's leg early but
    // passes body 0's nearest line only late, after it has passed body 1 altogether.
    let mut scene = Scene::new(
        &[],
        &[Vec3::new(-1.0, 0.0, 1.8), Vec3::new(-0.4, 0.0, 2.5)],
        FACING_Z,
    );
    scene.lie_down();
    scene.kill_and_settle(&[0, 1]);

    scene.look_along(-0.32, -0.12);

    let (far_nearest, near) = (look_profile(&scene, 0), look_profile(&scene, 1));
    let early = far_nearest.first_near.expect("the look passes body 0");
    let entered_later = near.first_near.expect("the look passes body 1");
    assert!(
        early + 0.2 < entered_later && far_nearest.nearest_at > near.nearest_at + 0.2,
        "the scene does not separate entering from nearest: body 0 is entered at {early} and \
         nearest at {}, body 1 entered at {entered_later} and nearest at {}",
        far_nearest.nearest_at,
        near.nearest_at
    );
    assert_eq!(scene.sim.body_in_view(), Some(0));
}

#[test]
fn a_wall_hides_a_body_half_a_metre_behind_it_from_a_look_that_passes_nothing_before_it() {
    let wall = (Vec3::new(-3.0, 0.0, 1.05), Vec3::new(3.0, 3.0, 1.15));
    let mut scene = Scene::new(&[wall], &[AHEAD], FACING_Z);
    scene.kill_and_settle(&[0]);
    scene.look_at_bone(0, Bone::FootL);

    let profile = look_profile(&scene, 0);

    assert!(
        profile.nearest_gap >= 0.5,
        "the look passes {} m from the body before the wall",
        profile.nearest_gap
    );
    assert_eq!(scene.sim.body_in_view(), None);
}

#[test]
fn a_wall_does_not_hide_a_body_the_look_passes_before_it() {
    let wall = (Vec3::new(-3.0, 0.0, 0.6), Vec3::new(3.0, 3.0, 0.7));
    let mut scene = Scene::new(&[wall], &[AHEAD], FACING_Z);
    scene.kill_and_settle(&[0]);
    scene.look_at_bone(0, Bone::HandL);

    let profile = look_profile(&scene, 0);

    assert!(
        profile.nearest_gap < NEAR - 0.02,
        "the look passes {} m from the body before the wall",
        profile.nearest_gap
    );
    assert!(
        scene.bone(0, Bone::HandL).z > 0.7 - 0.2,
        "the hand is behind the wall"
    );
    assert_eq!(scene.sim.body_in_view(), Some(0));
}

#[test]
fn looking_a_quarter_metre_past_the_end_of_the_head_offers_the_search() {
    let mut scene = Scene::new(&[], &[AHEAD], FACING_Z);
    scene.kill_and_settle(&[0]);
    let head = scene.bone(0, Bone::Head);
    let outwards = (head - scene.bone(0, Bone::Neck)).normalize();
    scene.look_at(head + outwards * 0.25);

    let profile = look_profile(&scene, 0);

    assert!(
        (0.2..NEAR - 0.02).contains(&profile.nearest_gap),
        "the look passes {} m from the body, not about a quarter of a metre",
        profile.nearest_gap
    );
    assert_eq!(scene.sim.body_in_view(), Some(0));
}

#[test]
fn looking_straight_down_at_a_bone_under_the_eye_offers_the_search() {
    // The head of a body that falls 1.2 m back from where it stood is under the eye.
    let mut scene = Scene::new(&[], &[Vec3::new(0.0, 0.0, 1.2)], FACING_Z);
    scene.kill_and_settle(&[0]);
    let head = scene.bone(0, Bone::Head);
    let eye = scene.sim.player_eye();
    assert!(
        Vec3::new(head.x - eye.x, 0.0, head.z - eye.z).length() < 0.05,
        "the head is not under the eye: {head:?} against {eye:?}"
    );

    scene.look_at_bone(0, Bone::Head);

    assert_eq!(scene.sim.body_in_view(), Some(0));
    assert!(scene.sim.use_target().is_some());
}

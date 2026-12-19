//! The fixed-tick simulation: player, rifle, dummies and the feedback they produce.
//! It holds no renderer, audio or UI handle.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};
use moho_core::rng::{SimRng, StreamId};
use moho_core::sim_math::{atan2, sin_cos};
use moho_level::NavMesh;
use moho_level::anim::{Animator, ClipPlayer, Playback, Pose};
use moho_physics::{
    CharacterBody, CharacterCommand, CharacterHandle, CharacterSpawn, CharacterState, HitVolume,
    MoveSettings, PhysicsWorld, first_person_view,
};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::arena::{Arena, FLIGHT_MARGIN, SETTLE_DT};
use crate::brain::{Brain, EnemyTuning, Percept, flat_distance, notices};
use crate::cover::{self, Threat};
use crate::input::{InventoryCommand, SearchlightCommand};
use crate::lean::lean_offset;
use crate::round::{RoundInFlight, step_round};
use crate::shot::{ShotRay, Strike, passes_within, resolve_shot};
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;

/// The body the player holds the rifle with: its model and the clip playback the sim advances.
/// Simulation state (ADR-0039); a frame poses a clone of the animator and never writes back.
#[derive(Clone, Debug)]
struct PlayerBody {
    model: Arc<moho_level::Model>,
    animator: Animator,
    /// The stride speeds of the model's gait clips, measured once.
    gaits: Gaits,
}

/// How far past a full lean the reach rays go, in metres, so the eye and the near plane stay
/// off a wall.
const LEAN_CLEARANCE: f32 = 0.15;
/// How far a leaned body part stays from the near face of a wall it must not cross, in metres,
/// and how far past its full-lean point its reach ray goes.
const PART_CLEARANCE: f32 = 0.02;
/// The most a wall's far face may lie past its near face, in metres, for the wall to count as
/// thin cover that a leaned body part must not cross.
const THIN_WALL_MAX: f32 = 0.3;
/// How much shorter than `THIN_WALL_MAX` the thickness ray is, in metres, so a thick wall's near
/// face, seen from inside, is not counted as a far face.
const THIN_RAY_MARGIN: f32 = 1e-3;
/// The most space between the points cast across a body part's outer face, in metres, in height
/// and depth.
const SAMPLE_SPACING: f32 = 0.04;
/// How far from the eye a control can be used, in metres.
pub const USE_REACH: f32 = 2.0;

/// Height of the shipped body's capsule centre above its feet, in metres: half its hull. For
/// code with no [`SimConfig`] at hand; the sim itself spawns the configured body.
pub const STAND_HEIGHT: f32 = SHIPPED_BODY.standing.hull.length / 2.0;

/// The capsule centre of `body` standing on the floor point `floor`.
fn standing_centre(body: &CharacterBody, floor: Vec3) -> Vec3 {
    floor + Vec3::Y * (body.standing.hull.length / 2.0)
}

/// The floor point `body` stands on with its capsule centred at `centre`.
pub(crate) fn standing_floor(body: &CharacterBody, centre: Vec3) -> Vec3 {
    centre - Vec3::Y * (body.standing.hull.length / 2.0)
}

/// Whether a body is being searched or its screen is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LootState {
    Idle,
    /// A search of `body` with `left` of its `total` ticks to go. `total` is the tuning the
    /// search began with, so a later change does not skew the share done.
    Searching {
        body: u16,
        left: u32,
        total: u32,
    },
    /// The screen shows `body`'s contents.
    Open {
        body: u16,
    },
}

/// How far a search has come: `elapsed` of its `total` ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchProgress {
    pub elapsed: u32,
    pub total: u32,
}

/// What a use press acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseTarget {
    /// The next-wave style control with this index.
    Control(u16),
    /// The dead enemy with this target number.
    Body(u16),
}

/// What the player looks at within reach of using it.
#[derive(Default)]
struct Sight {
    control: Option<u16>,
    body: Option<u16>,
}

/// The target number of the dummy at `index` in a spawn list.
///
/// # Panics
/// If `index` is more than a `u16` target number can name.
fn target_number(index: usize) -> u16 {
    u16::try_from(index).expect("an arena has fewer than 65536 dummies")
}

/// The target number and capsule centre of the `body` dummy at `index` in a spawn list,
/// for a dummy standing on the floor point `spawn`.
///
/// # Panics
/// If `index` is more than a `u16` target number can name.
pub(crate) fn dummy_at(body: &CharacterBody, index: usize, spawn: Vec3) -> (u16, Vec3) {
    (target_number(index), standing_centre(body, spawn))
}

/// The index of the waypoint nearest `spawn` on the ground plane, and the yaw that faces it.
///
/// # Panics
/// If `route` is empty.
fn nearest_waypoint(spawn: Vec3, route: &[Vec3]) -> (usize, f32) {
    let flat = |waypoint: Vec3| Vec2::new(waypoint.x - spawn.x, waypoint.z - spawn.z).length();
    let (index, waypoint) = route
        .iter()
        .copied()
        .enumerate()
        .min_by(|a, b| flat(a.1).total_cmp(&flat(b.1)))
        .expect("an arena with an enemy spawn has a patrol route");
    (index, atan2(waypoint.x - spawn.x, waypoint.z - spawn.z))
}

/// Whether a path from `from` ends within `arrive_radius` of `point`.
fn path_reaches(
    nav: &NavMesh,
    world: &PhysicsWorld,
    arrive_radius: f32,
    from: Vec3,
    point: Vec3,
) -> bool {
    nav.path(from, cover::floor_below(world, point))
        .and_then(|path| path.last().copied())
        .is_some_and(|end| flat_distance(end, point) <= arrive_radius)
}

/// Radius of the shipped body's capsule, in metres; two shipped bodies touch at twice this.
pub const CAPSULE_RADIUS: f32 = SHIPPED_BODY.standing.hull.radius;

/// Whether a sim starts with an enemy at each enemy spawn marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    AtMarkers,
    /// No enemies; the markers are remembered for [`SearchlightSim::spawn_enemy`].
    Empty,
}

/// Why [`SearchlightSim::spawn_enemy`] added no enemy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SpawnError {
    #[error("the arena has no enemy spawn marker {marker}")]
    UnknownMarker { marker: usize },
    #[error("enemy spawn marker {marker} is occupied")]
    OccupiedMarker { marker: usize },
    #[error("no more targets can be numbered")]
    TooManyTargets,
    #[error("enemy spawn marker {marker} has too few clear places for the group")]
    NoRoomForGroup { marker: usize },
}

/// Tuning the simulation is built with.
#[derive(Clone, Debug)]
pub struct SimConfig {
    pub move_settings: MoveSettings,
    /// The player's sprinting speed in m/s, before load and lean scale it, as
    /// `move_settings.max_speed` is the jog speed.
    pub sprint_speed: f32,
    /// The player's walking speed in m/s, used while any part of the move is backward, before
    /// load and lean scale it.
    pub backpedal_speed: f32,
    /// Downward acceleration of the world, m/s², positive down: it pulls the player (whose
    /// `move_settings.gravity` is `None`) and every rigid body.
    pub gravity: f32,
    /// The hull and eye of the player and every target. Named apart from `body`, the pools.
    pub character_body: CharacterBody,
    /// The ballistics and damage of every round the player can fire, by item.
    pub rounds: BTreeMap<ItemId, RoundStats>,
    /// The definition of every weapon the item catalog defines, by item: the held weapon's
    /// numbers are read from here.
    pub weapons: BTreeMap<ItemId, FirearmDef>,
    /// Ticks between one shot and the next allowed pull: shots on ticks `t` and
    /// `t + cooldown_ticks` are both allowed, one on `t + cooldown_ticks - 1` is not.
    pub cooldown_ticks: u32,
    /// Ticks to take the old magazine out: a reload pressed on tick `t` removes until
    /// `t + remove_ticks`.
    pub remove_ticks: u32,
    /// Ticks to seat a new magazine: a tactical reload (round in the chamber) pressed on
    /// tick `t` lets the weapon fire again on tick `t + remove_ticks + seat_ticks`.
    pub seat_ticks: u32,
    /// Ticks charging takes, added after the seat when the chamber is empty.
    pub charge_ticks: u32,
    /// Ticks a magazine check takes, for a weapon the config does not define.
    pub check_ticks: u32,
    /// The fraction of a check at which the player looks, for a weapon the config does not define.
    pub check_look_at: CheckLookAt,
    /// How much the player's barrel scales the speed rounds leave at.
    pub muzzle_velocity_factor: VelocityFactor,
    /// Where the player's rounds leave the rifle, from the eye in the view frame.
    pub muzzle: MuzzleOffset,
    /// Where the player's rounds aim along the crosshair ray.
    pub convergence: Convergence,
    /// Pools of the dummies', enemies' and the player's bodies.
    pub body: BodyProfile,
    /// The rifle in hand and the rig it reloads from.
    pub loadout: Loadout,
    /// How every enemy notices, aims and fires. `damage` and `cooldown_ticks` here are the
    /// enemies'; the fields above are the player's.
    pub enemy: EnemyTuning,
    /// The player's part the enemies aim at.
    pub enemy_aim_at: BodyPart,
    /// How far and how fast the player leans, and how much it slows walking.
    pub lean: LeanTuning,
    /// How long the stance legs take and how much each stance slows walking.
    pub stance: StanceTuning,
    /// When the player's held body walks and how far it pitches with the view.
    pub held_body: HeldBodyTuning,
    /// How wide the player's shots scatter while moving and how quickly that settles.
    pub accuracy: AccuracyTuning,
    /// Ticks one round takes to load from an ammo box.
    pub load_ticks: u32,
    /// Ticks a search of a dead enemy takes.
    pub search_ticks: u32,
    /// How far from the eye a body can be searched, in metres.
    pub search_reach: f32,
    /// How close to the use ray a body's point must pass for the body to be in view, in metres.
    pub body_radius: f32,
    /// What every enemy carried and wore, which it leaves as a body when it dies.
    pub enemy_remains: Remains,
    /// What an enemy of a grade carried and wore instead of `enemy_remains`, by grade.
    pub grade_remains: BTreeMap<Grade, Remains>,
    /// What the player's load is priced and resolved from.
    pub carry: CarryConfig,
}

impl SimConfig {
    /// What an enemy of `grade` leaves when it dies: its grade's remains, else `enemy_remains`.
    /// A target with no grade, a dummy, leaves `enemy_remains`.
    #[must_use]
    pub fn remains_for(&self, grade: Option<Grade>) -> &Remains {
        grade
            .and_then(|grade| self.grade_remains.get(&grade))
            .unwrap_or(&self.enemy_remains)
    }
}

/// The data the player's load and stats resolve from.
#[derive(Clone, Debug)]
pub struct CarryConfig {
    /// The attribute sheet, thresholds and baselines.
    pub player: PlayerDef,
    /// Every item the player can carry, by id, for its weight and stats.
    pub items: BTreeMap<ItemId, ItemDef>,
    /// The item id of the rifle in hand.
    pub weapon: ItemId,
}

/// The player's load and stat contributions at one moment, from [`SearchlightSim::carry_sheet`].
#[derive(Clone, Debug)]
pub struct CarrySheet {
    /// Everything carried and worn, in kilograms.
    pub load_kg: f32,
    /// What the player can carry, in kilograms.
    pub capacity: f32,
    /// How far load has taken the player's capability.
    pub state: LoadState,
    /// Every contribution to the player's stats, from equipment, load and stance.
    pub contributions: Vec<Contribution>,
    player: PlayerDef,
}

impl CarrySheet {
    /// The player's resolved `stat`.
    pub fn stat(&self, stat: Stat) -> f32 {
        resolve(stat, self.player.baseline(stat), 0.0, &self.contributions)
    }

    /// Where load, as a fraction of capacity, changes the player's state.
    pub fn thresholds(&self) -> &LoadThresholds {
        &self.player.thresholds
    }
}

/// Something the player should see, hear or read, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Feedback {
    /// A round was spent.
    Fired,
    /// The trigger was pulled on an empty chamber.
    Dry,
    /// A shot struck a part of a dummy.
    Hit {
        target: u16,
        part: BodyPart,
        report: HitReport,
        point: Vec3,
    },
    /// The player checked the magazine.
    MagazineCheck(MagazineReading),
    /// A reload finished.
    ReloadDone,
    /// The enemy numbered `target` fired a shot.
    EnemyFired { target: u16, from: Vec3 },
    /// An enemy shot struck `part` of the player; `from` is where the shot began.
    PlayerHit { part: BodyPart, from: Vec3 },
    /// The enemy numbered `target` died and left the arena.
    EnemyDied { target: u16 },
    /// A shot struck level geometry or a control at `point`, whose surface faces along `normal`.
    Impact { point: Vec3, normal: Vec3 },
    /// The player died.
    PlayerDied,
    /// A member of a group called out `kind` from `from`, the caller's eye.
    Callout { kind: CalloutKind, from: Vec3 },
    /// A weapon switch finished: the weapon taken in hand can fire.
    Drawn,
    /// A search finished, or a searched body was used again: the screen opens with the body
    /// numbered `body`.
    SearchOpened { body: u16 },
    /// The body went out of view or reach before the search finished.
    SearchCancelled,
    /// A control put `count` of the item `item` in the inventory.
    Given { item: ItemId, count: NonZeroU32 },
}

/// A dead enemy's remains lying where it fell, until the run restarts.
#[derive(Clone, Debug, PartialEq)]
pub struct DeadBody {
    /// The floor point the enemy died at.
    pub point: Vec3,
    /// The way the enemy faced when it died, in radians.
    pub yaw: f32,
    /// The body playing `death` once and then holding its last pose; `None` for a sim with no
    /// enemy body.
    pub animator: Option<Animator>,
    /// What it carried and wore, less what the player has taken.
    pub remains: Remains,
    /// The enemy's grade, or `None` for a target that had none.
    pub grade: Option<Grade>,
    /// Whether the player has finished searching it, which makes using it again instant.
    pub searched: bool,
}

/// The six hit volumes of the shipped-body player, the same boxes as a dummy's but tagged
/// [`SurfaceTag::Player`].
pub fn player_hit_volumes() -> [HitVolume; 6] {
    body_volumes(&SHIPPED_BODY, SurfaceTag::Player)
}

/// The six hit volumes of a shipped-body dummy numbered `target`, one per body part, in the
/// body frame around the capsule centre. Each is tagged `SurfaceTag::Part` for its part.
///
/// The body faces +Z at yaw 0, so its left side is +X. The head sits directly on the torso
/// and the legs under it, reaching the feet of the hull, so a level ray from the player's eye
/// height meets a part rather than passing through a gap at the neck.
pub fn dummy_hit_volumes(target: u16) -> [HitVolume; 6] {
    dummy_hit_volumes_of(&SHIPPED_BODY, target)
}

/// [`dummy_hit_volumes`] for a dummy built on `body`, whose legs reach the feet of its hull.
pub(crate) fn dummy_hit_volumes_of(body: &CharacterBody, target: u16) -> [HitVolume; 6] {
    body_volumes(body, |part| SurfaceTag::Part { target, part })
}

/// Torso box centre height above the capsule centre, in metres.
const TORSO_CENTRE_Y: f32 = 0.25;

/// Torso box half height, in metres.
const TORSO_HALF_Y: f32 = 0.35;

/// Head box centre height above the capsule centre, in metres.
const HEAD_CENTRE_Y: f32 = 0.72;

/// The hip pivot height above the capsule centre, in metres: the bottom of the torso box. The
/// lean rolls the upper body about it.
const HIP_Y: f32 = TORSO_CENTRE_Y - TORSO_HALF_Y;

/// The hip pivot the lean rolls `volumes` (the player's six, in [`BodyPart::ALL`] order) about,
/// the bottom of the torso box, and how far the head centre sits above it.
fn lean_pivot(volumes: &[HitVolume; 6]) -> (Vec3, f32) {
    let [head, torso, ..] = volumes;
    let hip = Vec3::new(0.0, torso.offset.y - torso.half_extents.y, 0.0);
    (hip, head.offset.y - hip.y)
}

/// `upright` (the player's volumes in [`BodyPart::ALL`] order) with `lean` laid over them: head,
/// torso and arms rolled about the hips and slid so the head follows the leaned eye; the legs
/// stay.
fn lean_volumes(upright: &[HitVolume; 6], lean: Lean, tuning: &LeanTuning) -> [HitVolume; 6] {
    let (hip, head_rise) = lean_pivot(upright);
    let offsets = leaned_parts(lean, tuning, head_rise);
    let mut leaned = *upright;
    for (volume, offset) in leaned.iter_mut().zip(offsets) {
        let (point, rotation) = offset.apply(volume.offset - hip, volume.rotation);
        volume.offset = point + hip;
        volume.rotation = rotation;
    }
    leaned
}

/// How much shallower than the thinnest of the torso and legs the hip piece is, in metres, so a
/// shot from the front or back meets any of those parts before the piece.
const HIP_PIECE_DEPTH_MARGIN: f32 = 0.01;

/// The smallest half extent a hip piece may have, in metres, to be worth holding.
const MIN_HIP_PIECE_HALF: f32 = 1e-3;

/// The seventh hit volume of a player who is not upright, reported as torso, spanning the hip
/// band that `volumes` (the six posed volumes in [`BodyPart::ALL`] order) leave open: across
/// from the outer edge of one leg to the other, up from the lower of the legs' tops and the
/// torso's lowest bottom corner to the highest point of the torso's and arms' bottom edges.
///
/// Built from the posed boxes, not the standing constants, so any pose that moves the six
/// parts gets a matching piece.
fn hip_piece(volumes: &[HitVolume; 6]) -> HitVolume {
    let of = |part: BodyPart| volumes[part.index()];
    let bottom_corners = |volume: HitVolume| {
        let half = volume.half_extents;
        [-1.0_f32, 1.0].into_iter().flat_map(move |x| {
            [-1.0_f32, 1.0].into_iter().map(move |z| {
                volume.offset + volume.rotation * Vec3::new(x * half.x, -half.y, z * half.z)
            })
        })
    };
    let torso = of(BodyPart::Torso);
    let legs = [of(BodyPart::LeftLeg), of(BodyPart::RightLeg)];
    let arms = [of(BodyPart::LeftArm), of(BodyPart::RightArm)];

    // Half the extent of the box's rotated shape along each world axis.
    let reach = |volume: HitVolume| {
        let axes = glam::Mat3::from_quat(volume.rotation);
        let half = volume.half_extents;
        axes.x_axis.abs() * half.x + axes.y_axis.abs() * half.y + axes.z_axis.abs() * half.z
    };

    let left = legs
        .iter()
        .map(|&leg| leg.offset.x - reach(leg).x)
        .fold(f32::INFINITY, f32::min);
    let right = legs
        .iter()
        .map(|&leg| leg.offset.x + reach(leg).x)
        .fold(f32::NEG_INFINITY, f32::max);
    let low = legs
        .iter()
        .map(|&leg| leg.offset.y + reach(leg).y)
        .chain(bottom_corners(torso).map(|corner| corner.y))
        .fold(f32::INFINITY, f32::min);
    let high = bottom_corners(torso)
        .chain(arms.into_iter().flat_map(bottom_corners))
        .map(|corner| corner.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let half_depth = legs
        .iter()
        .map(|&leg| reach(leg).z)
        .fold(reach(torso).z, f32::min)
        - HIP_PIECE_DEPTH_MARGIN;

    HitVolume {
        offset: Vec3::new((left + right) / 2.0, (low + high) / 2.0, 0.0),
        rotation: Quat::IDENTITY,
        half_extents: Vec3::new((right - left) / 2.0, (high - low) / 2.0, half_depth),
        tag: SurfaceTag::Player(BodyPart::Torso).into(),
    }
}

/// The hit volumes the physics world holds for the player: the six `leaned` volumes, and the
/// hip piece after them unless the body stands upright (`posed` is whether it is crouched or
/// blending) and the lean is upright.
fn player_world_volumes(leaned: &[HitVolume; 6], lean: Lean, posed: bool) -> Vec<HitVolume> {
    let mut volumes = leaned.to_vec();
    if lean.amount() != 0.0 || posed {
        let piece = hip_piece(leaned);
        // A body lying along the facing leaves no hip band: the piece would be flat or inverted.
        if piece.half_extents.min_element() > MIN_HIP_PIECE_HALF {
            volumes.push(piece);
        }
    }
    volumes
}

/// The engine's stance for the stance the rules want.
fn engine_stance(stance: Posture) -> moho_physics::Stance {
    match stance {
        Posture::Standing => moho_physics::Stance::Stand,
        Posture::Crouched => moho_physics::Stance::Crouch,
        Posture::Prone => moho_physics::Stance::Prone,
    }
}

/// The rules' stance for the engine's.
fn posture(stance: moho_physics::Stance) -> Posture {
    match stance {
        moho_physics::Stance::Stand => Posture::Standing,
        moho_physics::Stance::Crouch => Posture::Crouched,
        moho_physics::Stance::Prone => Posture::Prone,
    }
}

/// The stance the player wants and the key state that turns presses into it.
#[derive(Clone, Copy, Debug, Default)]
struct StanceInput {
    intent: StanceIntent,
    /// Whether the last tick's command held sprint, so a press can be told from a hold.
    sprint_held: bool,
    /// Whether the last tick's command held jump, so a press can be told from a hold.
    jump_held: bool,
    /// Whether a jump held since it was withheld is still held; it stays withheld until released
    /// so a key held through a stand-up does not jump once standing.
    jump_withheld: bool,
}

impl StanceInput {
    /// The command the engine gets: `command.movement` with the stance the player now wants,
    /// and with jump withheld while the player is not `standing` and wants to be (a jump from a
    /// crouch stands the player up instead).
    ///
    /// Crouch presses and the jump and sprint press edges (held this tick and not the last)
    /// update the intent first.
    fn command(&mut self, command: &SearchlightCommand, standing: bool) -> CharacterCommand {
        let mut intent = self.intent;
        if command.crouch {
            intent = intent.press(StanceKey::Crouch);
        }
        if command.prone {
            intent = intent.press(StanceKey::Prone);
        }
        if command.movement.jump && !self.jump_held {
            intent = intent.press(StanceKey::Jump);
        }
        if command.sprint && !self.sprint_held {
            intent = intent.press(StanceKey::Sprint);
        }
        self.sprint_held = command.sprint;
        self.jump_held = command.movement.jump;
        self.intent = intent;
        let upright = intent.wants() == Posture::Standing && standing;
        if !command.movement.jump {
            self.jump_withheld = false;
        } else if !upright {
            self.jump_withheld = true;
        }
        CharacterCommand {
            jump: command.movement.jump && !self.jump_withheld,
            stance: engine_stance(intent.wants()),
            ..command.movement
        }
    }

    /// Drops the intent the engine did not take: the body was in `before` at the start of the
    /// tick and its stance is `after` at the end. A leg that was still running, or a prone leg the
    /// engine defers while the body is in the air, is waited out, not judged.
    fn refuse(&mut self, before: &moho_physics::CharacterState, after: Posture) {
        let (from, stance) = (posture(before.from), posture(before.stance));
        if !self.intent.awaits_leg(from, stance)
            && !self.intent.awaits_ground(stance, before.grounded)
        {
            self.intent = refused(self.intent, stance, after);
        }
    }

    /// Records the sprint and jump levels of a tick that read no stance keys (the player is
    /// dead), so a key held through it is not a press afterwards.
    fn hold_keys(&mut self, sprint: bool, jump: bool) {
        self.sprint_held = sprint;
        self.jump_held = jump;
    }
}

/// The six hit volumes every body shares, in [`BodyPart::ALL`] order, each tagged by `tag_of`
/// for its part. The legs run from the torso's bottom to the feet of `body`'s hull.
fn body_volumes(body: &CharacterBody, tag_of: impl Fn(BodyPart) -> SurfaceTag) -> [HitVolume; 6] {
    let volume = |part, offset: Vec3, half_extents: Vec3| HitVolume {
        offset,
        rotation: Quat::IDENTITY,
        half_extents,
        tag: tag_of(part).into(),
    };
    let arm = Vec3::new(0.1, 0.3, 0.1);
    let torso_bottom = HIP_Y;
    let feet = -body.standing.hull.length / 2.0;
    let leg_centre_y = (torso_bottom + feet) / 2.0;
    let leg = Vec3::new(0.1, (torso_bottom - feet) / 2.0, 0.1);
    [
        volume(
            BodyPart::Head,
            Vec3::new(0.0, HEAD_CENTRE_Y, 0.0),
            Vec3::new(0.12, 0.12, 0.12),
        ),
        volume(
            BodyPart::Torso,
            Vec3::new(0.0, TORSO_CENTRE_Y, 0.0),
            Vec3::new(0.2, TORSO_HALF_Y, 0.12),
        ),
        volume(BodyPart::LeftArm, Vec3::new(0.3, 0.25, 0.0), arm),
        volume(BodyPart::RightArm, Vec3::new(-0.3, 0.25, 0.0), arm),
        volume(BodyPart::LeftLeg, Vec3::new(0.12, leg_centre_y, 0.0), leg),
        volume(BodyPart::RightLeg, Vec3::new(-0.12, leg_centre_y, 0.0), leg),
    ]
}

/// What the weapon in hand is doing; one thing at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Weapon {
    Ready,
    /// A reload is under way, stage by stage.
    Reloading {
        reload: Reload,
        kind: ReloadKind,
    },
    /// The weapon just taken in hand is being drawn; ready when the count of ticks left runs
    /// out. Nothing fires or reloads meanwhile.
    Drawing(u32),
    /// The player is looking the magazine over; the look reports its level once.
    Checking(Check),
}

/// The numbers of the weapon in hand.
#[derive(Clone, Copy, Debug)]
struct Handling {
    cooldown: u32,
    stages: StageTicks,
    factor: VelocityFactor,
    muzzle: MuzzleOffset,
    draw: u32,
    fire: FireBehaviour,
    check_ticks: u32,
    check_look_at: CheckLookAt,
}

/// Which reload is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadKind {
    /// The reload key: takes the next magazine from the rig when it finishes.
    Key,
    /// A magazine moved onto the weapon: already in hand.
    Hand,
}

/// A dummy or an enemy: a character with hit volumes and a body. Enemies also think.
#[derive(Debug)]
struct Target {
    /// `None` once an enemy died and left the world.
    handle: Option<CharacterHandle>,
    body: Body,
    /// `None` for a dummy.
    enemy: Option<Enemy>,
    /// Where the player stood when it put this enemy under fire, by a non-lethal hit or a near
    /// miss that reached the grade's count; read by the next percept step.
    under_fire: Option<Vec3>,
    /// Near misses taken since the last time this enemy was put under fire.
    near_misses: u32,
    /// The clip playback of a living enemy in a sim with an enemy body. Simulation state
    /// (ADR-0039); never a pose.
    animator: Option<Animator>,
}

#[derive(Clone, Copy, Debug)]
struct Enemy {
    brain: Brain,
    grade: Grade,
    /// The grade it fights as this tick: `grade` lifted by `lift`.
    effective: Grade,
    /// The grade of its living leader when that leader is near and in its sight this tick.
    lift: Option<Grade>,
    /// The group it belongs to, a place in the sim's `Groups`.
    group: GroupId,
}

/// The only player the sim has; the groups keep room for four.
const PLAYER_SLOT: PlayerSlot = PlayerSlot::FIRST;

/// The engine stream enemy aim error draws from; later draws add streams of their own.
const SPREAD_STREAM: StreamId = StreamId::named("searchlight.enemy_spread");

/// The engine stream the player's shot scatter draws from, apart from the enemies' so theirs
/// stay as they were.
const PLAYER_SPREAD_STREAM: StreamId = StreamId::named("searchlight.player_spread");

/// The engine stream the groups' wake delays draw from, apart from every aim stream.
const GROUP_STREAM: StreamId = StreamId::named("searchlight.group_tactics");

/// Metres from a marker to the ring of places a group stands on.
const FORMATION_RADIUS: f32 = 1.2;

/// The places round a marker a group stands on after its first member, in order: the four axis
/// points, then the four diagonals, all `FORMATION_RADIUS` out.
fn formation_ring() -> [Vec3; 8] {
    let axis = FORMATION_RADIUS;
    let diagonal = FORMATION_RADIUS * std::f32::consts::FRAC_1_SQRT_2;
    [
        Vec3::new(axis, 0.0, 0.0),
        Vec3::new(-axis, 0.0, 0.0),
        Vec3::new(0.0, 0.0, axis),
        Vec3::new(0.0, 0.0, -axis),
        Vec3::new(diagonal, 0.0, diagonal),
        Vec3::new(-diagonal, 0.0, diagonal),
        Vec3::new(diagonal, 0.0, -diagonal),
        Vec3::new(-diagonal, 0.0, -diagonal),
    ]
}

/// The weapon items of `config`: those its carry catalogue defines as weapons, and each weapon
/// the config defines on top of its catalogue item.
fn weapon_defs(config: &SimConfig) -> BTreeMap<ItemId, ItemDef> {
    let carry = &config.carry;
    let mut defs: BTreeMap<ItemId, ItemDef> = carry
        .items
        .iter()
        .filter(|(_, def)| matches!(def.kind, ItemKind::Weapon(_)))
        .map(|(id, def)| (id.clone(), def.clone()))
        .collect();
    for (id, weapon) in &config.weapons {
        if let Some(base) = carry.items.get(id) {
            defs.insert(
                id.clone(),
                ItemDef {
                    kind: ItemKind::Weapon(weapon.clone()),
                    ..base.clone()
                },
            );
        }
    }
    defs
}

/// A gunshot fired from `origin`, which any group in earshot may hear.
fn heard_shot(origin: Vec3) -> GroupEvent {
    GroupEvent {
        member: None,
        slot: PLAYER_SLOT,
        position: origin,
        source: KnownSource::Heard,
    }
}

/// The right and up axes across `forward` that an aim error turns a shot along; looking straight
/// up or down, where right is undefined, takes +X.
fn aim_basis(forward: Vec3) -> (Vec3, Vec3) {
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    (right, right.cross(forward))
}

/// The next draw of `rng`, uniform in `[-1, 1)`.
fn next_signed(rng: &mut SimRng) -> f32 {
    rng.next_f32() * 2.0 - 1.0
}

/// One round's path over the last tick, for drawing it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundTrace {
    pub id: u32,
    /// Where the round was at the start of the tick.
    pub from: Vec3,
    /// Where the tick left it: the new position, or the strike or bounce point.
    pub to: Vec3,
    pub heading: Vec3,
    /// Whether the round stopped this tick.
    pub ended: bool,
}

/// The world, the player, the rifle, the dummies and the enemies.
#[derive(Debug)]
pub struct SearchlightSim {
    world: PhysicsWorld,
    player: CharacterHandle,
    move_settings: MoveSettings,
    /// The speed of each gait before load and lean scale it.
    gait_speeds: GaitSpeeds,
    /// Simulation state.
    stamina: Stamina,
    /// The hull and eye of the player and every target.
    body: CharacterBody,
    /// The ballistics and damage of every round the player can fire.
    round_stats: BTreeMap<ItemId, RoundStats>,
    /// Every weapon item the player can equip, with the numbers of its own definition.
    weapon_defs: BTreeMap<ItemId, ItemDef>,
    /// Where a round may fly; one that leaves is gone.
    bounds: FlightBounds,
    /// The player's rounds in the air, in the order they were fired.
    rounds: Vec<RoundInFlight>,
    /// The id the next round fired gets; wraps.
    next_round_id: u32,
    /// Each round's path over the last tick, for drawing. Derived read-out rebuilt every tick
    /// from `rounds`; never saved (ADR-0040 rule 2).
    traces: Vec<RoundTrace>,
    cooldown_ticks: u32,
    remove_ticks: u32,
    seat_ticks: u32,
    charge_ticks: u32,
    muzzle_velocity_factor: VelocityFactor,
    loadout: Loadout,
    /// Indexed by target number: the dummies, then the enemies.
    targets: Vec<Target>,
    dummy_count: usize,
    player_body: Body,
    player_max_health: u32,
    route: Vec<Vec3>,
    covers: Vec<Vec3>,
    /// The arena's walkable area; empty for a sim without enemies.
    nav: Arc<NavMesh>,
    enemy: EnemyTuning,
    /// The player's six hit volumes standing upright, around the capsule centre of the standing
    /// hull.
    upright_volumes: [HitVolume; 6],
    /// The player's posed volumes with the lean as it stands now, in the body frame around the
    /// capsule centre.
    leaned_volumes: [HitVolume; 6],
    /// Whether the world holds the hip piece after `leaned_volumes`.
    hip_piece_held: bool,
    /// The stance the player wants and the key state that turns presses into it. Simulation
    /// state, saved with the rest of the sim.
    stance_input: StanceInput,
    stance_tuning: StanceTuning,
    aim_part: BodyPart,
    rng: SimRng,
    weapon: Weapon,
    /// Ticks left before a pull fires again; a reload that ends and a draw leave none.
    cooldown: u32,
    /// Whether the player sprints on this tick, set early in it; no reload starts while it is so.
    sprinting: bool,
    /// Whether the trigger's current press already reported an empty chamber, so a held trigger
    /// clicks once.
    dry_clicked: bool,
    lean: Lean,
    lean_tuning: LeanTuning,
    held_body_tuning: HeldBodyTuning,
    /// Whether the last tick's command held a lean, which the stance source reads. Simulation
    /// state; every stat contribution is derived from it and the loadout.
    leaning_held: bool,
    accuracy: Accuracy,
    /// The stance the body last came to rest in. A stance leg, even one turned back, leaves it
    /// as it was, so the cone tightens once the body has settled, never ahead of it.
    settled_stance: Posture,
    /// How far shots have kicked the view up, on top of the player's own pitch.
    kick: Kick,
    /// Whether the player has touched ground since spawning: a fresh spawn reads airborne until
    /// its first move, and that is not a jump.
    landed: bool,
    accuracy_tuning: AccuracyTuning,
    /// Draws the direction of each of the player's shots within the cone of `accuracy`.
    player_rng: SimRng,
    /// The enemies' groups, in the order they were made.
    groups: Groups,
    /// Draws the wake delay of each group member.
    group_rng: SimRng,
    /// What reached the groups during the last tick, merged at the start of the next one.
    group_events: Vec<GroupEvent>,
    outbox: Vec<Feedback>,
    /// Lethal player shots on enemies since the sim was built or last restarted.
    kills: u32,
    /// The bodies enemies left, by target number.
    bodies: BTreeMap<u16, DeadBody>,
    /// Whether a body is being searched or its screen is open.
    loot: LootState,
    /// The magazine being loaded from an ammo box, if one is.
    loading: Option<Loading>,
    /// What a restart rebuilds the characters from, in the same world.
    origin: (Spawns, SimConfig),
    /// The body the player holds the rifle with, if the sim was given one.
    held_body: Option<PlayerBody>,
}

/// A magazine being loaded from an ammo box, one round per load time.
#[derive(Clone, Debug)]
struct Loading {
    magazine: Source,
    from: usize,
    ticks_left: u32,
}

/// Where a sim's characters start.
#[derive(Clone, Debug)]
struct Spawns {
    player: Vec3,
    dummies: Vec<Vec3>,
    /// Enemies standing from the start, a prefix of the targets after the dummies.
    enemies: Vec<Vec3>,
    /// Every enemy spawn marker the arena has, whether or not an enemy starts on it.
    markers: Vec<Vec3>,
    route: Vec<Vec3>,
    covers: Vec<Vec3>,
    nav: Arc<NavMesh>,
    bounds: FlightBounds,
    /// The body the player holds the rifle with, which starts its idle clip on every assemble.
    player_model: Option<Arc<moho_level::Model>>,
    /// The stride speeds of the player body's gait clips, kept so a restart need not measure them.
    player_gaits: Option<Gaits>,
    /// The body every enemy is drawn as, whose idle clip starts on every spawn.
    enemy_model: Option<Arc<moho_level::Model>>,
    /// The stride speeds of the enemy body's gait clips.
    enemy_gaits: Option<Gaits>,
}

impl PlayerBody {
    /// `model` playing `rifle_idle` from its start, looping, its aim chain on the spine bones it
    /// has; `gaits` are the stride speeds measured on it.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    fn new(model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        let animator = crate::fp_body::idle_animator(&model);
        Self {
            model,
            animator,
            gaits,
        }
    }
}

/// `body` as a target has it: targets are never asked to lie down, so they have no prone stature.
fn standing_or_crouching_only(body: CharacterBody) -> CharacterBody {
    CharacterBody {
        prone: None,
        ..body
    }
}

/// A target standing on the floor point `spawn` as target number `index`. With a route and a
/// grade it is an enemy of that grade, facing the nearest waypoint; without, a dummy.
fn new_target(
    world: &mut PhysicsWorld,
    index: usize,
    spawn: Vec3,
    enemy: Option<(&[Vec3], Grade, GroupId)>,
    profile: BodyProfile,
    body: CharacterBody,
) -> Target {
    let target = target_number(index);
    let centre = standing_centre(&body, spawn);
    let (enemy, yaw) = match enemy {
        Some((route, grade, group)) => {
            let (nearest, yaw) = nearest_waypoint(spawn, route);
            let brain = Brain::Patrol { next: nearest };
            (
                Some(Enemy {
                    brain,
                    grade,
                    effective: grade,
                    lift: None,
                    group,
                }),
                yaw,
            )
        }
        None => (None, 0.0),
    };
    let handle = world.add_character(CharacterSpawn {
        position: centre,
        yaw,
        pitch: 0.0,
        body,
    });
    world
        .set_hit_volumes(
            handle,
            &body_volumes(&body, |part| SurfaceTag::Part { target, part }),
        )
        .expect("the target was added a moment ago");
    Target {
        handle: Some(handle),
        body: Body::new(profile),
        enemy,
        under_fire: None,
        near_misses: 0,
        animator: None,
    }
}

/// The playback of enemy `number` standing: `rifle_idle` looping, its aim chain on the spine
/// bones `model` has, started `number` times 0.618 of the clip into it so enemies do not breathe
/// in step.
///
/// # Panics
/// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
fn new_enemy_animator(model: &moho_level::Model, number: u16) -> Animator {
    let mut animator = crate::fp_body::idle_animator(model);
    let duration = model.clips()[animator.base().clip()].duration();
    animator.advance(model, f32::from(number) * 0.618 * duration);
    animator
}

/// The playback of an enemy that just died: `death` once, from its start.
///
/// # Panics
/// When `model` lacks `death`; [`crate::body::check`] refuses such a body at launch.
fn dying_animator(model: &moho_level::Model) -> Animator {
    let death = crate::fp_body::DEATH_CLIP;
    let base = ClipPlayer::new(model, death, Playback::Once)
        .unwrap_or_else(|error| panic!("the enemy body was checked for {death}: {error}"));
    Animator::new(base)
}

/// The animator of the enemy numbered `number` when the sim draws enemies as `model`, none
/// without a body.
fn enemy_animator_for(model: Option<&moho_level::Model>, number: u16) -> Option<Animator> {
    model.map(|model| new_enemy_animator(model, number))
}

impl SearchlightSim {
    /// A sim over `world` (static geometry already in), the player standing at
    /// `player_spawn` and one dummy at each of `dummy_spawns`, numbered by position in the
    /// slice. Spawns are floor points: capsule centres sit half the configured hull above them.
    ///
    /// # Panics
    /// If `dummy_spawns` holds more dummies than a `u16` target number can name.
    pub fn new(
        world: PhysicsWorld,
        player_spawn: Vec3,
        dummy_spawns: &[Vec3],
        config: SimConfig,
    ) -> Self {
        let spawns = Spawns {
            player: player_spawn,
            dummies: dummy_spawns.to_vec(),
            enemies: Vec::new(),
            markers: Vec::new(),
            route: Vec::new(),
            covers: Vec::new(),
            nav: Arc::default(),
            bounds: FlightBounds::around(
                std::iter::once(player_spawn).chain(dummy_spawns.iter().copied()),
                FLIGHT_MARGIN,
            ),
            player_model: None,
            player_gaits: None,
            enemy_model: None,
            enemy_gaits: None,
        };
        Self::assemble(world, spawns, config)
    }

    fn assemble(mut world: PhysicsWorld, spawns: Spawns, config: SimConfig) -> Self {
        world.set_gravity(config.gravity);
        let player = world.add_character(CharacterSpawn {
            body: config.character_body,
            ..CharacterSpawn::from(standing_centre(&config.character_body, spawns.player))
        });
        let player_volumes = body_volumes(&config.character_body, SurfaceTag::Player);
        world
            .set_hit_volumes(player, &player_volumes)
            .expect("the player was added a moment ago");
        let mut targets = Vec::new();
        let mut groups = Groups::default();
        for (index, &spawn) in spawns.dummies.iter().chain(&spawns.enemies).enumerate() {
            let enemy = (index >= spawns.dummies.len()).then(|| {
                let grade = Grade::default();
                let group = groups.add(vec![(MemberId(target_number(index)), grade)]);
                (spawns.route.as_slice(), grade, group)
            });
            let mut target = new_target(
                &mut world,
                index,
                spawn,
                enemy,
                config.body,
                standing_or_crouching_only(config.character_body),
            );
            if target.enemy.is_some() {
                target.animator =
                    enemy_animator_for(spawns.enemy_model.as_deref(), target_number(index));
            }
            targets.push(target);
        }
        // Index the new hit volumes so the first tick's rays can strike them.
        world.step(SETTLE_DT);
        let held_body = spawns
            .player_model
            .clone()
            .zip(spawns.player_gaits)
            .map(|(model, gaits)| PlayerBody::new(model, gaits));
        let mut sim = Self {
            world,
            player,
            move_settings: config.move_settings,
            gait_speeds: GaitSpeeds {
                walk: config.backpedal_speed,
                jog: config.move_settings.max_speed,
                sprint: config.sprint_speed,
            },
            stamina: Stamina::full(config.carry.player.baseline(Stat::Stamina)),
            body: config.character_body,
            round_stats: config.rounds.clone(),
            weapon_defs: weapon_defs(&config),
            bounds: spawns.bounds,
            rounds: Vec::new(),
            next_round_id: 0,
            traces: Vec::new(),
            cooldown_ticks: config.cooldown_ticks,
            remove_ticks: config.remove_ticks,
            seat_ticks: config.seat_ticks,
            charge_ticks: config.charge_ticks,
            muzzle_velocity_factor: config.muzzle_velocity_factor,
            loadout: config.loadout.clone(),
            targets,
            dummy_count: spawns.dummies.len(),
            player_body: Body::new(config.body),
            player_max_health: config.body.max_health,
            route: spawns.route.clone(),
            covers: spawns.covers.clone(),
            nav: spawns.nav.clone(),
            enemy: config.enemy,
            upright_volumes: player_volumes,
            leaned_volumes: player_volumes,
            hip_piece_held: false,
            stance_input: StanceInput::default(),
            stance_tuning: config.stance,
            aim_part: config.enemy_aim_at,
            rng: SimRng::new(config.enemy.seed, SPREAD_STREAM),
            weapon: Weapon::Ready,
            cooldown: 0,
            sprinting: false,
            dry_clicked: false,
            lean: Lean::default(),
            lean_tuning: config.lean,
            held_body_tuning: config.held_body,
            leaning_held: false,
            accuracy: Accuracy::default(),
            settled_stance: Posture::Standing,
            kick: Kick::default(),
            landed: false,
            accuracy_tuning: config.accuracy,
            player_rng: SimRng::new(config.enemy.seed, PLAYER_SPREAD_STREAM),
            groups,
            group_rng: SimRng::new(config.enemy.seed, GROUP_STREAM),
            group_events: Vec::new(),
            outbox: Vec::new(),
            kills: 0,
            bodies: BTreeMap::new(),
            loot: LootState::Idle,
            loading: None,
            origin: (spawns, config),
            held_body,
        };
        // Full against the pool the start kit resolves to, not the bare baseline.
        sim.stamina = Stamina::full(sim.stat(Stat::Stamina));
        sim
    }

    /// This sim with the player holding the rifle in `model`, a rigged humanoid with the clips
    /// `rifle_idle` and `rifle_walk`, whose measured stride speeds are `gaits` (from
    /// [`crate::body::check`]). Without one the sim has no player pose. A restart keeps it.
    ///
    /// The body starts `rifle_idle` looping, its aim chain on the spine bones it has.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_player_body(mut self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        self.origin.0.player_model = Some(Arc::clone(&model));
        self.origin.0.player_gaits = Some(gaits);
        self.held_body = Some(PlayerBody::new(model, gaits));
        self
    }

    /// This sim with every enemy, now and from a spawn or restart on, drawn as `model`, a rigged
    /// humanoid with the clips `rifle_idle`, `rifle_walk` and `death`, whose measured stride speeds
    /// are `gaits` (from [`crate::body::check`]).
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_enemy_body(mut self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        self.origin.0.enemy_gaits = Some(gaits);
        self.origin.0.enemy_model = Some(Arc::clone(&model));
        for (index, target) in self.targets.iter_mut().enumerate() {
            if target.enemy.is_some() {
                target.animator = enemy_animator_for(Some(&model), target_number(index));
            }
        }
        self
    }

    /// The playback state of enemy `index` (enemy order); `None` for a sim with no enemy body, a
    /// dead enemy or no such enemy.
    pub fn enemy_animator(&self, index: usize) -> Option<&Animator> {
        self.targets
            .get(self.dummy_count + index)?
            .animator
            .as_ref()
    }

    /// Advances every enemy's and every dead body's clips by `dt`, before the tick's commands
    /// (the [`Animator`] tick order).
    fn advance_enemy_bodies(&mut self, dt: f32) {
        let Some(model) = self.origin.0.enemy_model.as_deref() else {
            return;
        };
        for animator in self
            .targets
            .iter_mut()
            .filter_map(|target| target.animator.as_mut())
        {
            animator.advance(model, dt);
        }
        for animator in self
            .bodies
            .values_mut()
            .filter_map(|body| body.animator.as_mut())
        {
            animator.advance(model, dt);
        }
    }

    /// Plays the clip each living enemy's ground speed calls for and pitches its body with its
    /// aim, as the player's body is.
    fn pose_enemy_bodies(&mut self) {
        let (Some(model), Some(gaits)) = (
            self.origin.0.enemy_model.as_deref(),
            self.origin.0.enemy_gaits.as_ref(),
        ) else {
            return;
        };
        let tuning = self.held_body_tuning;
        for target in &mut self.targets {
            let (Some(handle), Some(animator)) = (target.handle, target.animator.as_mut()) else {
                continue;
            };
            let state = self
                .world
                .character(handle)
                .expect("a living enemy is in the world");
            crate::fp_body::pose_from_state(model, animator, &state, gaits, &tuning);
        }
    }

    /// The player's body posed as of the last tick; `None` for a sim with no player body.
    pub fn player_pose(&self) -> Option<Pose> {
        self.held_body
            .as_ref()
            .map(|body| body.animator.pose(&body.model))
    }

    /// The physics world, read-only, for a camera that probes it.
    pub fn world(&self) -> &PhysicsWorld {
        &self.world
    }

    /// The player's playback state, which a frame clones to pose the body; `None` for a sim with
    /// no player body.
    pub fn player_animator(&self) -> Option<&Animator> {
        self.held_body.as_ref().map(|body| &body.animator)
    }

    /// Advances the player body's clips by `dt`, before the tick's commands (the [`Animator`]
    /// tick order).
    fn advance_player_body(&mut self, dt: f32) {
        if let Some(body) = &mut self.held_body {
            body.animator.advance(&body.model, dt);
        }
    }

    /// Plays the clip the player's ground speed calls for, switching only when it changes, and
    /// pitches the body with the view within its limit.
    fn pose_player_body(&mut self) {
        let state = self.player();
        let tuning = self.held_body_tuning;
        let Some(body) = &mut self.held_body else {
            return;
        };
        crate::fp_body::pose_from_state(
            &body.model,
            &mut body.animator,
            &state,
            &body.gaits,
            &tuning,
        );
    }

    /// Runs one tick of `dt` seconds.
    ///
    /// While the player is dead only `command.restart` is read, and it puts every character
    /// back at its spawn, as a fresh sim over the same world would have them. Otherwise the
    /// player body's clips advance, the enemies perceive and move, the player's stamina steps and
    /// the player moves (at sprint speed while sprinting, at the backpedal walk speed with any backward part,
    /// slower while a lean is held), the world
    /// steps, the player body takes the clip and pitch of the moved
    /// player, the player's lean blends within the room beside it, the player's rounds in flight
    /// step, the player's weapon actions apply (a pull sends a round that first steps next tick,
    /// or under `command.simple` hits at once), then the enemies that decided to fire do, and
    /// enemies that died leave the world.
    pub fn tick(&mut self, command: &SearchlightCommand, dt: f32) {
        self.traces.clear();
        if self.player_body.is_dead() {
            self.loot = LootState::Idle;
            self.loading = None;
            self.stance_input
                .hold_keys(command.sprint, command.movement.jump);
            if command.restart {
                self.restart();
            }
            return;
        }
        self.advance_player_body(dt);
        self.advance_enemy_bodies(dt);
        let firing = self.move_enemies(dt);
        self.leaning_held = command.lean.is_some();
        let mut movement = self.stance_input.command(command, self.is_standing());
        let before = self.player();
        movement.yaw_delta = self.capped_turn(movement.yaw_delta, dt);
        let sheet = self.carry_sheet();
        let pool = sheet.stat(Stat::Stamina);
        let sprinting = self.sprint_permitted(command.sprint, &movement, pool);
        let gait = self
            .gait_speeds
            .speed(Gait::of(movement.forward, movement.right, sprinting));
        let settings = MoveSettings {
            max_speed: gait * sheet.stat(Stat::MovementSpeed),
            ..self.move_settings
        };
        self.stamina
            .step(sprinting, pool, dt, &sheet.player.stamina_tuning());
        self.world
            .move_character(self.player, &movement, &settings, dt)
            .expect("the sim never removes the player");
        self.stance_input
            .refuse(&before, posture(self.player().stance));
        // Before the world steps, which is when volumes take effect, so the volumes follow the
        // body through its stance legs.
        self.apply_player_volumes();
        self.world.step(dt);
        self.pose_player_body();
        self.pose_enemy_bodies();
        self.step_lean(command.lean, dt);
        self.step_rounds(command.round_gravity.gravity(), dt);

        self.sprinting = sprinting;
        if sprinting {
            self.interrupt_action();
        }
        self.advance_weapon();
        if let Some(slot) = command.switch {
            self.switch_weapon(slot);
        }
        if command.fire {
            self.dry_clicked = false;
            self.pull_trigger(command.simple);
        } else if command.fire_held
            && matches!(
                self.weapon,
                Weapon::Ready | Weapon::Reloading { .. } | Weapon::Checking(_)
            )
            && self.handling().fire == FireBehaviour::FullAuto
        {
            self.pull_trigger(command.simple);
        }
        if command.reload {
            self.begin_reload();
        }
        // After the weapon acts, so a shot leaves in the cone the crosshair last showed.
        self.step_accuracy(dt);
        if command.check {
            self.begin_check();
        }

        self.fire_enemies(&firing, command.god_mode);
        self.remove_dead_enemies();
        if self.player_body.is_dead() {
            // Death ends looting on the tick it happens: no queued move applies.
            self.loot = LootState::Idle;
            self.loading = None;
            self.outbox.push(Feedback::PlayerDied);
        } else {
            self.step_looting(command);
        }
    }

    /// Applies the inventory command, then advances the search or starts one on a use press.
    fn step_looting(&mut self, command: &SearchlightCommand) {
        // Any inventory command ends a load first, since it can shift the indices the load holds.
        if command.inventory.is_some() {
            self.loading = None;
        }
        match command.inventory {
            Some(InventoryCommand::Close) => {
                if matches!(self.loot, LootState::Open { .. }) {
                    self.loot = LootState::Idle;
                }
            }
            Some(InventoryCommand::Move { from, to }) => self.move_item(from, to),
            Some(InventoryCommand::Wear { from }) => self.wear(from),
            Some(InventoryCommand::Load { magazine, from }) => {
                self.begin_load(magazine, from, self.load_time(command));
            }
            Some(InventoryCommand::HandReload { from }) => self.begin_hand_reload(from),
            Some(InventoryCommand::Equip { from }) => self.equip(from),
            None => self.step_loading(self.load_time(command)),
        }
        match self.loot {
            LootState::Searching { body, left, total } => {
                if self.body_in_view() != Some(body) {
                    self.loot = LootState::Idle;
                    self.outbox.push(Feedback::SearchCancelled);
                } else if left <= 1 {
                    self.open_body(body);
                } else {
                    self.loot = LootState::Searching {
                        body,
                        left: left - 1,
                        total,
                    };
                }
            }
            LootState::Idle | LootState::Open { .. } if command.use_pressed => {
                if let Some(UseTarget::Body(body)) = self.use_target() {
                    let searched = self.bodies.get(&body).is_some_and(|dead| dead.searched);
                    let ticks = self.config().search_ticks;
                    if searched || ticks == 0 {
                        self.open_body(body);
                    } else {
                        self.loot = LootState::Searching {
                            body,
                            left: ticks,
                            total: ticks,
                        };
                    }
                }
            }
            LootState::Idle | LootState::Open { .. } => {}
        }
    }

    /// Wears the rig or backpack at inventory index `from`, on the gear screen only: a search or
    /// an open body ignores it. A new rig stops a reload under way, so the weapon in hand keeps the
    /// magazine it has; a hand reload's staged magazine goes back to the inventory. A refused
    /// wear changes nothing.
    fn wear(&mut self, from: usize) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(from, "wear ignored while looting");
            return;
        }
        let items = &self.origin.1.carry.items;
        match self.loadout.wear(|id| items.get(id), from) {
            Ok(Worn::Rig) => {
                self.interrupt_reload();
            }
            Ok(Worn::Backpack) => {}
            Err(refused) => tracing::debug!(%refused, from, "wear refused"),
        }
    }

    /// Starts reloading the weapon in hand with the magazine at `from`, on the gear screen only: a search
    /// or an open body ignores it. Only an inventory source is accepted, and nothing starts
    /// while a reload runs or when the loadout refuses the magazine.
    fn begin_hand_reload(&mut self, from: Source) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(?from, "hand reload ignored while looting");
            return;
        }
        let Source::Inventory(index) = from else {
            tracing::debug!(?from, "hand reload refused: not an inventory source");
            return;
        };
        if !self.can_start_reload() {
            tracing::debug!(index, "hand reload refused: a reload, a draw or a sprint");
            return;
        }
        // Planned before the magazine is taken out of the inventory, so a refusal reorders nothing.
        let Some(plan) = ReloadPlan::for_staged(self.loadout.held_weapon()) else {
            tracing::debug!(index, "hand reload refused: the weapon has no use for it");
            return;
        };
        if let Err(refused) = self.loadout.begin_hand_reload(index) {
            tracing::debug!(%refused, index, "hand reload refused");
            return;
        }
        self.start_reload(plan, ReloadKind::Hand);
    }

    /// Ticks one round takes to load: the command's setting, or the config's when the command
    /// carries none.
    fn load_time(&self, command: &SearchlightCommand) -> u32 {
        command.load_ticks.unwrap_or(self.config().load_ticks)
    }

    /// Starts loading the magazine at `magazine` from the box at inventory index `from`, on the
    /// gear screen only: a search or an open body ignores it. A load the loadout would refuse
    /// (not a magazine and a box, another caliber, a full magazine) changes nothing and starts
    /// no load.
    fn begin_load(&mut self, magazine: Source, from: usize, load_ticks: u32) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(?magazine, from, "load ignored while looting");
            return;
        }
        let items = &self.config().carry.items;
        if let Err(refused) = self.loadout.check_load(magazine, from, |id| items.get(id)) {
            tracing::debug!(%refused, ?magazine, from, "load refused");
            return;
        }
        self.loading = Some(Loading {
            magazine,
            from,
            ticks_left: load_ticks,
        });
    }

    /// Counts the load down and puts a round in when its time is up. The load ends on a full
    /// magazine, an empty box, a refusal, a search or loot screen, or a reload that took the
    /// magazine being loaded into the weapon in hand.
    fn step_loading(&mut self, load_ticks: u32) {
        let Some(mut load) = self.loading.take() else {
            return;
        };
        if !matches!(self.loot, LootState::Idle) {
            return;
        }
        if load.ticks_left > 1 {
            load.ticks_left -= 1;
            self.loading = Some(load);
            return;
        }
        let items = &self.origin.1.carry.items;
        match self
            .loadout
            .load_one(load.magazine, load.from, |id| items.get(id))
        {
            Ok(LoadStep::Loaded) => {
                load.ticks_left = load_ticks;
                self.loading = Some(load);
            }
            Ok(LoadStep::MagazineFull | LoadStep::BoxEmptied) => {}
            Err(refused) => tracing::debug!(%refused, "load refused"),
        }
    }

    /// The magazine being loaded from an ammo box, if one is.
    pub fn loading(&self) -> Option<Source> {
        self.loading.as_ref().map(|load| load.magazine)
    }

    /// Marks `body` searched and opens its screen.
    fn open_body(&mut self, body: u16) {
        if let Some(dead) = self.bodies.get_mut(&body) {
            dead.searched = true;
        }
        self.loot = LootState::Open { body };
        self.outbox.push(Feedback::SearchOpened { body });
    }

    /// Whether `point` lies within the search reach of `eye`.
    fn within_search_reach(&self, eye: Vec3, point: Vec3) -> bool {
        point.distance(eye) <= self.config().search_reach
    }

    /// The number of the body being looted, only while it lies within the search reach.
    fn looted_in_reach(&self) -> Option<u16> {
        let eye = self.player_eye();
        self.looting().filter(|number| {
            self.bodies
                .get(number)
                .is_some_and(|dead| self.within_search_reach(eye, dead.point))
        })
    }

    /// Whether a body screen is open on a body that lies beyond the search reach.
    pub fn looted_out_of_reach(&self) -> bool {
        self.looting().is_some() && self.looted_in_reach().is_none()
    }

    /// Moves one item for the player, the body being looted taking part only while it lies
    /// within the search reach. A refused move changes nothing.
    fn move_item(&mut self, from: Source, to: Place) {
        let remains = self
            .looted_in_reach()
            .and_then(|number| self.bodies.get_mut(&number))
            .map(|dead| &mut dead.remains);
        if let Err(refused) = self.loadout.move_item(remains, from, to) {
            tracing::debug!(%refused, ?from, ?to, "inventory move refused");
        }
    }

    /// Moves the player's spread by how fast they ran this tick, against the unleaned walking
    /// speed, and remembers the stance the body last came to rest in (a reversed leg leaves the
    /// engine's `from` at the in-between stance, so the cone reads this instead).
    fn step_accuracy(&mut self, dt: f32) {
        let state = self.player();
        let ground_speed = Vec3::new(state.velocity.x, 0.0, state.velocity.z).length();
        // A sim that cannot walk reads any drift as standing still rather than dividing by zero.
        let ratio = if self.max_speed() > 0.0 {
            ground_speed / self.max_speed()
        } else {
            0.0
        };
        if state.from == state.stance {
            self.settled_stance = posture(state.stance);
        }
        self.landed |= state.grounded;
        let grounded = state.grounded || !self.landed;
        self.accuracy = self
            .accuracy
            .step(ratio, grounded, dt, &self.accuracy_tuning);
        self.kick = self.kick.step(dt, &self.accuracy_tuning);
    }

    /// Blends the lean toward `want`, held short of any wall beside the player.
    fn step_lean(&mut self, want: Option<LeanSide>, dt: f32) {
        let reach = if want.is_none() && self.lean.amount() == 0.0 {
            LeanReach::FULL
        } else {
            self.lean_reach(want)
        };
        let lean = self.lean.step(want, reach, dt, &self.lean_tuning);
        if lean != self.lean {
            self.lean = lean;
            // Rays after this, this tick's shots included, meet the new lean.
            self.apply_player_volumes();
        }
    }

    /// Whether the body is settled standing: no stance leg is running.
    pub fn is_standing(&self) -> bool {
        let state = self.player();
        state.stance == moho_physics::Stance::Stand && state.from == moho_physics::Stance::Stand
    }

    /// The stature of `stance`. Mirrors the engine: a body without a prone stature crouches in
    /// it, and one without a crouched stature stands in both.
    fn stature(&self, stance: moho_physics::Stance) -> &moho_physics::Stature {
        let body = &self.body;
        match stance {
            moho_physics::Stance::Stand => &body.standing,
            moho_physics::Stance::Crouch => body.crouched.as_ref().unwrap_or(&body.standing),
            moho_physics::Stance::Prone => body
                .prone
                .as_ref()
                .or(body.crouched.as_ref())
                .unwrap_or(&body.standing),
        }
    }

    /// How far along its leg the player's stance is, in `[0, 1]`. Mirrors the engine's eye blend:
    /// a prone leg takes `prone_ticks`, any other `crouch_ticks`, and no leg or no ticks is done.
    fn leg_fraction(&self) -> f32 {
        let state = self.player();
        let ticks = if state.from == moho_physics::Stance::Prone
            || state.stance == moho_physics::Stance::Prone
        {
            self.move_settings.prone_ticks
        } else {
            self.move_settings.crouch_ticks
        };
        if ticks == 0 || state.from == state.stance {
            1.0
        } else {
            f32::from(state.progress) / f32::from(ticks)
        }
    }

    /// The yaw turn in radians the player's body takes in a tick of `dt` seconds out of
    /// `yaw_delta`: capped at the prone turn rate while prone, in a prone leg, or settled crouched
    /// and wanting prone (the prone leg starts on this tick, before the body shows it).
    fn capped_turn(&self, yaw_delta: f32, dt: f32) -> f32 {
        self.capped_by(self.stance_input.intent, yaw_delta, dt)
    }

    /// [`Self::capped_turn`] as the next tick will have it once `next`, the command not yet
    /// ticked, has been read: its stance presses count.
    pub fn previewed_turn(&self, yaw_delta: f32, dt: f32, next: &SearchlightCommand) -> f32 {
        let mut input = self.stance_input;
        input.command(next, self.is_standing());
        self.capped_by(input.intent, yaw_delta, dt)
    }

    fn capped_by(&self, intent: StanceIntent, yaw_delta: f32, dt: f32) -> f32 {
        let state = self.player();
        let (from, stance) = (posture(state.from), posture(state.stance));
        let settled_crouched = from == Posture::Crouched && stance == Posture::Crouched;
        let to = if settled_crouched
            && intent.wants() == Posture::Prone
            && !intent.awaits_ground(stance, state.grounded)
        {
            Posture::Prone
        } else {
            stance
        };
        cap_turn(yaw_delta, from, to, dt, &self.stance_tuning)
    }

    /// The lean tuning the view reads now: the shift and roll of the stance the body is in,
    /// blended by the leg fraction through a stance leg.
    pub fn lean_view_tuning(&self) -> LeanTuning {
        let (from, to, fraction) = self.stance_leg();
        self.lean_tuning.view_in(from, to, fraction)
    }

    /// How the held body's height is pinned now: `Floor` settled standing, otherwise the head
    /// under the eye plus the lift of the stance, blended by the leg fraction through a leg.
    pub fn vertical_hold(&self) -> VerticalHold {
        let (from, to, fraction) = self.stance_leg();
        vertical_hold(from, to, fraction, &self.held_body_tuning)
    }

    /// The lean tuning the player's volumes read now, blended like [`Self::lean_view_tuning`].
    fn lean_body_tuning(&self) -> LeanTuning {
        let (from, to, fraction) = self.stance_leg();
        self.lean_tuning.body_in(from, to, fraction)
    }

    /// The stance leg the player is in: where it started, where it heads and how far along it is.
    fn stance_leg(&self) -> (Posture, Posture, f32) {
        let state = self.player();
        (
            posture(state.from),
            posture(state.stance),
            self.leg_fraction(),
        )
    }

    /// The player's six volumes as the body is posed now, in the body frame around the capsule
    /// centre: the stance blended by the leg fraction. A feet-anchored leg measures each part up
    /// from the feet; a head-anchored one (an airborne leg) down from the top of the hull, as the
    /// engine measures the eye, so the volumes stay with the view.
    fn posed_volumes(&self) -> [HitVolume; 6] {
        let state = self.player();
        if self.is_standing() {
            return self.upright_volumes;
        }
        let (from, to, fraction) = self.stance_leg();
        let posed = blended_pose(from, to, fraction);
        let (from_pose, to_pose) = (pose(from), pose(to));
        let hull_top = |stance| self.stature(stance).hull.length;
        let (top_from, top_to) = (hull_top(state.from), hull_top(state.stance));
        let centre_above_feet = self.body.centre_above_feet(state.stance);
        let top = top_to - centre_above_feet;
        let mut volumes = self.upright_volumes;
        for (slot, (volume, part)) in volumes.iter_mut().zip(BodyPart::ALL).enumerate() {
            let blended = posed[slot];
            let y = match state.anchor {
                moho_physics::Anchor::Feet => blended.offset.y - centre_above_feet,
                moho_physics::Anchor::Head => {
                    let depth_from = top_from - from_pose[slot].offset.y;
                    let depth_to = top_to - to_pose[slot].offset.y;
                    top - (depth_from + (depth_to - depth_from) * fraction)
                }
            };
            *volume = HitVolume {
                offset: Vec3::new(blended.offset.x, y, blended.offset.z),
                rotation: blended.rotation,
                half_extents: blended.half_extents,
                tag: SurfaceTag::Player(part).into(),
            };
        }
        volumes
    }

    /// Poses the player's volumes for the body and lean as they stand now, and hands them to the
    /// world if they changed.
    fn apply_player_volumes(&mut self) {
        let posed = self.posed_volumes();
        let leaning = self.lean.amount() != 0.0;
        let not_standing = !self.is_standing();
        let leaned = if leaning {
            lean_volumes(&posed, self.lean, &self.lean_body_tuning())
        } else {
            posed
        };
        let piece = leaning || not_standing;
        if leaned != self.leaned_volumes || piece != self.hip_piece_held {
            self.leaned_volumes = leaned;
            self.hip_piece_held = piece;
            self.world
                .set_hit_volumes(
                    self.player,
                    &player_world_volumes(&leaned, self.lean, not_standing),
                )
                .expect("the sim never removes the player");
        }
    }

    /// How much of a full lean each side has room for: the less of one level ray per side out of
    /// the upright eye and, for the side leaned toward or held, the room for the body's corners.
    /// A side neither wanted nor held reads the eye's room alone.
    fn lean_reach(&self, want: Option<LeanSide>) -> LeanReach {
        let state = self.player();
        let eye = state.eye_position();
        let shift = self.lean_view_tuning().shift;
        let room = |direction: Vec3| {
            let strike = resolve_shot(
                &self.world,
                ShotRay {
                    origin: eye,
                    direction,
                    range: shift + LEAN_CLEARANCE,
                    ignore: Some(self.player),
                },
            );
            match strike {
                Some(strike) if shift > 0.0 => {
                    ((strike.distance - LEAN_CLEARANCE) / shift).clamp(0.0, 1.0)
                }
                _ => 1.0,
            }
        };
        let right = lean_offset(state.yaw, 1.0);
        let held = self.lean.side();
        let body_room = |side: LeanSide| {
            if want == Some(side) || held == Some(side) {
                self.body_room(side, right)
            } else {
                1.0
            }
        };
        LeanReach {
            left: room(-right).min(body_room(LeanSide::Left)),
            right: room(right).min(body_room(LeanSide::Right)),
        }
    }

    /// How much of a full lean toward `side` the head, torso and that side's arm have room for
    /// before a corner comes out the far side of a wall. `right` is the player's right in the
    /// world.
    ///
    /// A grid of points across each part's outer face, at most `SAMPLE_SPACING` apart in height
    /// and depth with the face's edges included, is cast to level from the centre line at each
    /// point's fully leaned height and depth. A thin wall met there stops the point short of its
    /// near face; a thick wall is left to the eye ray.
    fn body_room(&self, side: LeanSide, right: Vec3) -> f32 {
        let state = self.player();
        let (toward, arm) = match side {
            LeanSide::Left => (-right, BodyPart::LeftArm),
            LeanSide::Right => (right, BodyPart::RightArm),
        };
        let body_out = side.outward();
        let forward = Vec3::Y.cross(right);
        let posed = self.posed_volumes();
        let (hip, head_rise) = lean_pivot(&posed);
        let body_tuning = self.lean_body_tuning();
        let upper = leaned_parts(Lean::full(side), &body_tuning, head_rise)[0];
        let parts = [BodyPart::Head, BodyPart::Torso, arm];

        // Points per axis across a face edge `length` long, ends included.
        let across = |length: f32| (length / SAMPLE_SPACING).ceil().max(1.0) as usize;
        let mut samples = Vec::new();
        for part in parts {
            let volume = posed[part.index()];
            let half = volume.half_extents;
            let (rows, columns) = (across(2.0 * half.y), across(2.0 * half.z));
            for row in 0..=rows {
                for column in 0..=columns {
                    let local = Vec3::new(
                        body_out.x * half.x,
                        half.y * (2.0 * row as f32 / rows as f32 - 1.0),
                        half.z * (2.0 * column as f32 / columns as f32 - 1.0),
                    );
                    let point = volume.offset + volume.rotation * local - hip;
                    let moved = upper.apply(point, Quat::IDENTITY).0 + hip;
                    let origin = state.position + Vec3::Y * moved.y + forward * moved.z;
                    samples.push(RoomCorner {
                        point,
                        limit: self.sample_limit(origin, toward, moved.dot(body_out)),
                    });
                }
            }
        }
        lean_room(side, &samples, &body_tuning, head_rise)
    }

    /// How far toward `toward` from `origin` (on the centre line, at a sample's height and
    /// depth) the sample may go when a full lean would take it `travel` metres out, or `None`
    /// when no thin wall stops it.
    ///
    /// A wall is thin when a ray back out of it, square to the struck face from `THIN_WALL_MAX`
    /// behind it, meets its far face; square, so a wall met at an angle reads its own thickness.
    /// Level boxes are two-sided meshes, so that ray hits a thick wall's faces from inside only
    /// past its range, which stops short of the near face.
    fn sample_limit(&self, origin: Vec3, toward: Vec3, travel: f32) -> Option<f32> {
        let cast = |origin: Vec3, direction: Vec3, range: f32| {
            resolve_shot(
                &self.world,
                ShotRay {
                    origin,
                    direction,
                    range,
                    ignore: Some(self.player),
                },
            )
        };
        let strike = cast(origin, toward, travel + PART_CLEARANCE)?;
        // The struck face's normal, turned to point into the wall.
        let into = if strike.normal.dot(toward) > 0.0 {
            strike.normal
        } else {
            -strike.normal
        };
        let beyond = strike.point + into * THIN_WALL_MAX;
        let thin = cast(beyond, -into, THIN_WALL_MAX - THIN_RAY_MARGIN).is_some();
        thin.then_some(strike.distance - PART_CLEARANCE)
    }

    /// Puts every character back at its spawn in the same world, as a fresh sim would be.
    fn restart(&mut self) {
        let mut world = std::mem::replace(&mut self.world, PhysicsWorld::new());
        let characters = self
            .targets
            .iter()
            .filter_map(|target| target.handle)
            .chain([self.player]);
        for handle in characters {
            world
                .remove_character(handle)
                .expect("the sim removes each of its characters once");
        }
        let (spawns, config) = self.origin.clone();
        // A sprint or jump key held through the restart is not a new press.
        let StanceInput {
            sprint_held,
            jump_held,
            ..
        } = self.stance_input;
        *self = Self::assemble(world, spawns, config);
        self.stance_input.hold_keys(sprint_held, jump_held);
    }

    /// Where the centre of the player's `part` is in the world, with the lean as it stands now.
    fn leaned_centre(&self, part: BodyPart) -> Vec3 {
        let state = self.player();
        let (sin, cos) = sin_cos(state.yaw / 2.0);
        let facing = Quat::from_xyzw(0.0, sin, 0.0, cos);
        state.position + facing * self.leaned_volumes[part.index()].offset
    }

    /// Where the enemies aim: the chosen part of the player's body as it stands now.
    fn player_aim_point(&self) -> Vec3 {
        self.leaned_centre(self.aim_part)
    }

    /// Lets every living enemy look for the player, think and move; returns the indices of
    /// those that want to fire.
    fn move_enemies(&mut self, dt: f32) -> Vec<usize> {
        self.merge_groups();
        self.apply_lifts();
        let aim = self.player_aim_point();
        let threat = Threat {
            eye: self.player_eye(),
            aim,
        };
        let sight_points = [
            threat.eye,
            self.leaned_centre(BodyPart::Head),
            self.leaned_centre(BodyPart::Torso),
        ];
        let mut claims: Vec<Option<usize>> = self
            .targets
            .iter()
            .map(|target| {
                target
                    .handle
                    .and(target.enemy)
                    .and_then(|enemy| enemy.brain.claim())
            })
            .collect();
        let mut firing = Vec::new();
        let nav = &self.nav;
        let eye_height = self.eye_height();
        for (index, target) in self.targets.iter_mut().enumerate().skip(self.dummy_count) {
            let (Some(handle), Some(enemy)) = (target.handle, target.enemy.as_mut()) else {
                continue;
            };
            let tuning = self.enemy.graded(enemy.effective);
            let state = self
                .world
                .character(handle)
                .expect("a living enemy is in the world");
            let eye = state.eye_position();
            let sees_player = sight_points.iter().any(|&point| {
                resolve_shot(
                    &self.world,
                    ShotRay {
                        origin: eye,
                        direction: point - eye,
                        range: tuning.sight_range,
                        ignore: Some(handle),
                    },
                )
                .is_some_and(|strike| matches!(strike.tag, SurfaceTag::Player(_)))
            });
            let under_fire = target.under_fire.take();
            let member = MemberId(target_number(index));
            if let Some(from) = under_fire {
                self.group_events.push(GroupEvent {
                    member: Some(member),
                    slot: PLAYER_SLOT,
                    position: from,
                    source: KnownSource::Hit,
                });
            }
            let offer = under_fire.and_then(|_| {
                let taken: Vec<usize> = claims
                    .iter()
                    .enumerate()
                    .filter(|&(other, _)| other != index)
                    .filter_map(|(_, claim)| *claim)
                    .collect();
                let seeker = cover::Seeker {
                    from: state.position,
                    threat,
                    enemy_eye: eye_height,
                };
                cover::offer(
                    &self.world,
                    &self.covers,
                    &taken,
                    seeker,
                    &tuning,
                    |point| {
                        path_reaches(
                            nav,
                            &self.world,
                            tuning.arrive_radius,
                            state.position,
                            point,
                        )
                    },
                )
            });
            let percept = Percept {
                position: state.position,
                yaw: state.yaw,
                eye,
                pitch: state.pitch,
                target: sees_player.then_some(aim),
                under_fire,
                offer,
                alert: self
                    .groups
                    .get(enemy.group)
                    .and_then(|group| group.alert_for(member, PLAYER_SLOT)),
            };
            let engaged = matches!(enemy.brain, Brain::Engage { .. });
            if sees_player && (engaged || notices(&percept, aim, &tuning)) {
                self.group_events.push(GroupEvent {
                    member: Some(member),
                    slot: PLAYER_SLOT,
                    position: aim,
                    source: KnownSource::Seen,
                });
            }
            let position = state.position;
            let world = &self.world;
            let steer = |goal| {
                nav.path(position, cover::floor_below(world, goal))
                    .and_then(|path| path.get(1).copied())
            };
            let intent = enemy
                .brain
                .think(&self.route, &percept, &tuning, &steer, dt);
            claims[index] = enemy.brain.claim();
            let command = CharacterCommand {
                forward: intent.forward,
                yaw_delta: intent.yaw_delta,
                pitch_delta: intent.pitch_delta,
                ..CharacterCommand::default()
            };
            self.world
                .move_character(handle, &command, &self.move_settings, dt)
                .expect("a living enemy is in the world");
            if intent.fire {
                firing.push(index);
            }
        }
        firing
    }

    /// Merges what reached the groups during the last tick, drawing wake delays from the group
    /// stream, and logs each group that has just begun to wake.
    fn merge_groups(&mut self) {
        let tuning = WakeTuning {
            hearing_range: self.enemy.hearing_range,
            wake_min_ticks: self.enemy.wake_min_ticks,
            wake_max_ticks: self.enemy.wake_max_ticks,
        };
        let world = &self.world;
        let targets = &self.targets;
        let rng = &mut self.group_rng;
        let stirred = self.groups.merge(
            &self.group_events,
            &|member| {
                targets
                    .get(usize::from(member.0))
                    .and_then(|target| target.handle)
                    .and_then(|handle| world.character(handle))
                    .expect("a member of a group is a living enemy in the world")
                    .position
            },
            &mut || rng.next_f32(),
            &tuning,
        );
        self.group_events.clear();
        for group in stirred {
            let known = self
                .groups
                .get(group)
                .and_then(|group| group.knowledge[PLAYER_SLOT.index()]);
            if let Some(known) = known {
                tracing::debug!(
                    group = group.0,
                    source = ?known.source,
                    position = ?known.position,
                    "a group wakes"
                );
            }
        }
    }

    /// Fires the enemies in `firing`, in order, skipping any that died this tick and all of
    /// them once the player is dead.
    fn fire_enemies(&mut self, firing: &[usize], god_mode: bool) {
        if firing.is_empty() {
            return;
        }
        let aim = self.player_aim_point();
        for &index in firing {
            if self.player_body.is_dead() {
                break;
            }
            let target = &self.targets[index];
            let Some(handle) = target.handle.filter(|_| !target.body.is_dead()) else {
                continue;
            };
            let enemy = target.enemy.expect("only enemies fire");
            let tuning = self.enemy.graded(enemy.effective);
            let state = self
                .world
                .character(handle)
                .expect("a living enemy is in the world");
            let eye = state.eye_position();
            let direction = self.with_spread(aim - eye, tuning.aim_error);
            self.outbox.push(Feedback::EnemyFired {
                target: u16::try_from(index).expect("target numbers fit a u16"),
                from: eye,
            });
            self.group_events.push(heard_shot(eye));
            let strike = resolve_shot(
                &self.world,
                ShotRay {
                    origin: eye,
                    direction,
                    range: tuning.sight_range,
                    ignore: Some(handle),
                },
            );
            if let Some(Strike {
                tag: SurfaceTag::Player(part),
                ..
            }) = strike
            {
                if !god_mode {
                    self.player_body.hit(part, tuning.damage);
                }
                self.outbox.push(Feedback::PlayerHit { part, from: eye });
            }
        }
    }

    /// `direction` turned off by up to `aim_error` radians either way across and up.
    fn with_spread(&mut self, direction: Vec3, aim_error: f32) -> Vec3 {
        let forward = direction.normalize_or_zero();
        let (right, up) = aim_basis(forward);
        let across = next_signed(&mut self.rng) * aim_error;
        let rise = next_signed(&mut self.rng) * aim_error;
        forward + right * across + up * rise
    }

    /// Takes enemies whose body died out of the world, so shots pass through.
    fn remove_dead_enemies(&mut self) {
        let mut leaderless = Vec::new();
        for (index, target) in self.targets.iter_mut().enumerate().skip(self.dummy_count) {
            if !target.body.is_dead() {
                continue;
            }
            if let Some(handle) = target.handle.take() {
                let number = u16::try_from(index).expect("target numbers fit a u16");
                let grade = target.enemy.map(|enemy| enemy.grade);
                let state = self
                    .world
                    .character(handle)
                    .expect("a living enemy is in the world");
                let dying = target
                    .animator
                    .take()
                    .zip(self.origin.0.enemy_model.as_deref())
                    .map(|(_, model)| dying_animator(model));
                self.bodies.insert(
                    number,
                    DeadBody {
                        point: standing_floor(&self.body, state.position),
                        yaw: state.yaw,
                        animator: dying,
                        remains: self.origin.1.remains_for(grade).clone(),
                        grade,
                        searched: false,
                    },
                );
                self.world
                    .remove_character(handle)
                    .expect("a living enemy is in the world");
                let led = target.enemy.map(|enemy| enemy.group).filter(|&group| {
                    self.groups
                        .get(group)
                        .is_some_and(|group| group.leader() == MemberId(number))
                });
                self.groups.remove_member(MemberId(number));
                self.outbox.push(Feedback::EnemyDied { target: number });
                leaderless.extend(led);
            }
        }
        for group in leaderless {
            self.call_leader_down(group);
        }
    }

    /// Has a surviving member of `group` call out that its leader is down: the caller is picked
    /// once every death of the tick is applied, so a member that died this tick never calls.
    fn call_leader_down(&mut self, group: GroupId) {
        let Some(group) = self.groups.get(group) else {
            return;
        };
        let caller = group.caller(|member| {
            self.targets[usize::from(member.0)]
                .enemy
                .expect("a group member is an enemy")
                .grade
        });
        let from = caller
            .and_then(|member| self.targets.get(usize::from(member.0)))
            .and_then(|target| self.eye_of(target));
        if let Some(from) = from {
            self.outbox.push(Feedback::Callout {
                kind: CalloutKind::LeaderDown,
                from,
            });
        }
    }

    /// The eye of `target`'s character, or `None` once it left the world.
    fn eye_of(&self, target: &Target) -> Option<Vec3> {
        let state = self.world.character(target.handle?)?;
        Some(state.eye_position())
    }

    /// The grade of the leader `member` of `group` is lifted under: the leader's grade when it
    /// is another living member within `lift_range` eye to eye with no level geometry between
    /// (characters do not block). `None` for the leader itself and for a group without one.
    fn lift_for(&self, index: usize, group: GroupId) -> Option<Grade> {
        let group = self
            .groups
            .get(group)
            .filter(|group| group.leader_alive())?;
        let leader = usize::from(group.leader().0);
        if leader == index {
            return None;
        }
        let leader = self.targets.get(leader)?;
        let (from, to) = (self.eye_of(&self.targets[index])?, self.eye_of(leader)?);
        let in_sight = from.distance(to) <= self.enemy.lift_range
            && !cover::world_blocks(&self.world, from, to);
        in_sight.then_some(leader.enemy?.grade)
    }

    /// Sets what each living group member fights as this tick from its leader's grade. Nothing
    /// is stored beyond this tick's result, so the lift ends the tick its cause does.
    fn apply_lifts(&mut self) {
        let mut lifts = Vec::new();
        for (index, target) in self.targets.iter().enumerate().skip(self.dummy_count) {
            if let Some(enemy) = target.enemy.filter(|_| target.handle.is_some()) {
                lifts.push((index, self.lift_for(index, enemy.group)));
            }
        }
        for (index, lift) in lifts {
            if let Some(enemy) = self.targets[index].enemy.as_mut() {
                if enemy.lift.is_some() != lift.is_some() {
                    tracing::debug!(enemy = index, lifted = lift.is_some(), "the lift changed");
                }
                enemy.lift = lift;
                enemy.effective = effective_grade(enemy.grade, lift);
            }
        }
    }

    fn advance_weapon(&mut self) {
        self.cooldown = self.cooldown.saturating_sub(1);
        match &mut self.weapon {
            Weapon::Ready => {}
            Weapon::Reloading { reload, kind } => {
                let kind = *kind;
                let step = reload.step();
                self.after_step(step, kind);
            }
            Weapon::Drawing(left) if *left > 1 => *left -= 1,
            Weapon::Drawing(_) => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
            Weapon::Checking(check) => {
                let step = check.step();
                if matches!(step, CheckStep::Look | CheckStep::LookDone) {
                    self.report_magazine();
                }
                if matches!(step, CheckStep::Done | CheckStep::LookDone) {
                    self.weapon = Weapon::Ready;
                }
            }
        }
    }

    /// Starts a magazine check from a weapon that is ready, not cooling down and not sprinting.
    /// With no magazine in, nothing plays and the reading, none, comes at once.
    fn begin_check(&mut self) {
        if !matches!(self.weapon, Weapon::Ready) || self.cooldown > 0 || self.sprinting {
            return;
        }
        if self.loadout.held_weapon().magazine().is_none() {
            self.report_magazine();
            return;
        }
        let handling = self.handling();
        self.weapon = Weapon::Checking(Check::start(handling.check_ticks, handling.check_look_at));
        if let (Some(ticks), Some(body)) =
            (NonZeroU32::new(handling.check_ticks), &mut self.held_body)
        {
            crate::fp_body::play_upper_body_action(
                &body.model,
                &mut body.animator,
                crate::body::CHECK_CLIP,
                ticks,
            );
        }
    }

    /// Cuts the magazine check under way, if any, and drops its clip. A look that already
    /// landed stays reported.
    fn cancel_check(&mut self) {
        let Weapon::Checking(check) = &self.weapon else {
            return;
        };
        tracing::debug!(looked = check.cancel(), "the magazine check was cut");
        self.weapon = Weapon::Ready;
        if let Some(body) = &mut self.held_body {
            body.animator.cancel_action();
        }
    }

    /// Cuts what the player's hands are doing with the weapon: a reload or a magazine check.
    fn interrupt_action(&mut self) {
        self.interrupt_reload();
        self.cancel_check();
    }

    /// Reports the level of the magazine in hand as it is now.
    fn report_magazine(&mut self) {
        let reading = self.magazine_reading();
        self.outbox.push(Feedback::MagazineCheck(reading));
    }

    fn pull_trigger(&mut self, simple: bool) {
        // A pull with a round chambered cuts a reload and fires; with none it does nothing.
        if self.cooldown > 0 {
            return;
        }
        match self.weapon {
            Weapon::Ready | Weapon::Checking(_) => {}
            Weapon::Reloading { .. } if self.loadout.held_weapon().is_chambered() => {}
            _ => return,
        }
        let (from, to, fraction) = self.stance_leg();
        // Between the two legs of standing <-> prone the body is settled crouched for a tick, but
        // the next leg is already wanted and starts on the next tick.
        let intent = self.stance_input.intent;
        let between_legs = from == Posture::Crouched
            && to == Posture::Crouched
            && intent.wants() != Posture::Crouched
            && !intent.awaits_ground(to, self.player().grounded);
        if hands_busy(from, to, fraction >= 1.0) || between_legs {
            return;
        }
        self.interrupt_action();
        match self.loadout.fire() {
            Shot::Dry => {
                if !self.dry_clicked {
                    self.dry_clicked = true;
                    self.outbox.push(Feedback::Dry);
                }
            }
            Shot::Fired(round) => {
                self.outbox.push(Feedback::Fired);
                let handling = self.handling();
                self.cooldown = handling.cooldown;
                self.release_round(&round, simple, handling);
            }
        }
    }

    /// Sends the player's `round` on its way: a hitscan ray under Simple, else a round in flight.
    fn release_round(&mut self, round: &ItemId, simple: bool, handling: Handling) {
        let state = self.player();
        // The kick turns the view up, within the pitch limit, so the muzzle, the aim ray and the
        // spread cone all follow it; the player's own pitch is left as it is.
        let view = first_person_view(&state, &state, 1.0, (0.0, self.kick.radians()));
        let eye = self.leaned_eye(&state);
        let Some(&stats) = self.round_stats.get(round) else {
            tracing::warn!(%round, "the round has no stats, nothing is fired");
            return;
        };

        let muzzle = self.muzzle_position(eye, view.forward);
        let to_muzzle = muzzle - eye;
        // A wall between the eye and the muzzle takes the round: the gun is in it or past it. The
        // round then leaves the eye for the muzzle and meets the wall first, with no spread.
        let (origin, direction) = if self
            .shot_along(eye, to_muzzle, to_muzzle.length())
            .is_some()
        {
            (eye, to_muzzle.normalize_or(view.forward))
        } else {
            let aim_hit = self.shot_along(eye, view.forward, self.bounds.reach());
            let aim = aim_point(
                eye,
                view.forward,
                aim_hit.map(|strike| strike.distance),
                self.config().convergence,
            );
            let toward_aim = (aim - muzzle).normalize_or(view.forward);
            (muzzle, self.scattered(toward_aim))
        };
        self.group_events.push(heard_shot(origin));
        self.accuracy = self.accuracy.fired(&self.accuracy_tuning);
        self.kick = self.kick.fired(&self.accuracy_tuning);
        if simple {
            let launch = stats.ballistics.through_barrel(handling.factor);
            let dealt = arrival_damage(
                stats.damage,
                stats.ballistics.muzzle_velocity,
                launch.muzzle_velocity,
            );
            self.hitscan(origin, direction, state.position, dealt);
        } else {
            self.fly_round(origin, direction, stats, state.position, handling);
        }
    }

    /// Where the player's muzzle is: the configured offset from `eye` in the view looking along
    /// `forward`, rolled with the lean.
    fn muzzle_position(&self, eye: Vec3, forward: Vec3) -> Vec3 {
        let (right, up) = aim_basis(forward);
        let (sin, cos) = sin_cos(self.lean.roll(&self.lean_view_tuning()));
        self.handling()
            .muzzle
            .place(eye, right * cos - up * sin, up * cos + right * sin, forward)
    }

    /// What the world strikes within `range` of `origin` along `direction`, ignoring the player.
    fn shot_along(&self, origin: Vec3, direction: Vec3, range: f32) -> Option<Strike> {
        resolve_shot(
            &self.world,
            ShotRay {
                origin,
                direction,
                range,
                ignore: Some(self.player),
            },
        )
    }

    /// Puts a round in the air at `origin` along `direction`, fired from `from`.
    fn fly_round(
        &mut self,
        origin: Vec3,
        direction: Vec3,
        stats: RoundStats,
        from: Vec3,
        handling: Handling,
    ) {
        let RoundStats { ballistics, damage } = stats;
        let launch = ballistics.through_barrel(handling.factor);
        let id = self.next_round_id;
        self.next_round_id = id.wrapping_add(1);
        self.traces.push(RoundTrace {
            id,
            from: origin,
            to: origin,
            heading: direction,
            ended: false,
        });
        self.rounds.push(RoundInFlight {
            id,
            flight: Flight::fired(origin, direction, &launch),
            ballistics,
            damage,
            shooter: Some(self.player),
            from,
            near_missed: Vec::new(),
        });
    }

    /// `forward` turned off by a draw uniform in the cone of the player's spread. A spread of
    /// nothing leaves it as it is and draws nothing.
    fn scattered(&mut self, forward: Vec3) -> Vec3 {
        let spread = self.player_spread();
        if spread <= 0.0 {
            return forward;
        }
        let u = self.player_rng.next_f32();
        let v = self.player_rng.next_f32();
        let (across, rise) = disc_offset(u, v, spread);
        let (right, up) = aim_basis(forward);
        forward + right * across + up * rise
    }

    /// One ray from `origin` along `direction` to the edge of the flight bounds, resolved on
    /// the spot as a player's shot fired from `from`.
    fn hitscan(&mut self, origin: Vec3, direction: Vec3, from: Vec3, damage: u32) {
        let strike = self.shot_along(origin, direction, self.bounds.reach());
        let end = strike.map_or(origin + direction * self.bounds.reach(), |strike| {
            strike.point
        });
        self.land_player_shot(origin, end, strike, from, damage, &mut Vec::new());
    }

    /// Steps every round in flight once, in the order they were fired, and drops those that
    /// ended.
    fn step_rounds(&mut self, gravity: f32, dt: f32) {
        let mut rounds = std::mem::take(&mut self.rounds);
        rounds.retain_mut(|round| {
            let origin = round.flight.position;
            let step = step_round(&self.world, round, gravity, dt);
            let ended = step.strike.is_some()
                || step.flight.is_spent()
                || !self.bounds.contains(step.flight.position);
            self.traces.push(RoundTrace {
                id: round.id,
                from: origin,
                to: step.end,
                heading: step.end - origin,
                ended,
            });
            self.land_player_shot(
                origin,
                step.end,
                step.strike,
                round.from,
                arrival_damage(
                    round.damage,
                    round.ballistics.muzzle_velocity,
                    step.flight.velocity.length(),
                ),
                &mut round.near_missed,
            );
            if !ended {
                round.flight = step.flight;
            }
            !ended
        });
        self.rounds = rounds;
    }

    /// Resolves the player's shot along `origin` to `end`, which stopped at `strike`: counts
    /// near misses on the enemies it passed, once each per `near_missed`, and lands a hit on
    /// a part it struck. A strike on level geometry or a control queues a `Feedback::Impact`
    /// with the strike's point and normal.
    fn land_player_shot(
        &mut self,
        origin: Vec3,
        end: Vec3,
        strike: Option<Strike>,
        from: Vec3,
        damage: u32,
        near_missed: &mut Vec<u16>,
    ) {
        let hit = strike.and_then(|strike| match strike.tag {
            SurfaceTag::Part { target, part } => Some((target, part)),
            SurfaceTag::World | SurfaceTag::Control(_) => {
                self.outbox.push(Feedback::Impact {
                    point: strike.point,
                    normal: strike.normal,
                });
                None
            }
            SurfaceTag::Player(_) => None,
        });
        let struck = hit.map(|(target, _)| usize::from(target));
        self.record_near_misses(origin, end, struck, from, near_missed);
        if let Some((target, part)) = hit {
            self.apply_player_hit(target, part, damage, from, end);
        }
    }

    /// Counts a near miss for every living enemy but `struck` that the segment from `origin` to
    /// `end` passed within the near-miss radius of and that is not in `near_missed`, adds them
    /// to it, and puts those whose count reached their grade's under fire from `from`.
    fn record_near_misses(
        &mut self,
        origin: Vec3,
        end: Vec3,
        struck: Option<usize>,
        from: Vec3,
        near_missed: &mut Vec<u16>,
    ) {
        let radius = self.enemy.near_miss_radius;
        for (index, target) in self.targets.iter_mut().enumerate().skip(self.dummy_count) {
            let (Some(handle), Some(enemy)) = (target.handle, target.enemy) else {
                continue;
            };
            let number = target_number(index);
            if struck == Some(index) || near_missed.contains(&number) {
                continue;
            }
            let Some(needed) = enemy.effective.near_misses_to_cover() else {
                continue;
            };
            let centre = self
                .world
                .character(handle)
                .expect("a living enemy is in the world")
                .position;
            if !passes_within(origin, end, centre, radius) {
                continue;
            }
            near_missed.push(number);
            target.near_misses += 1;
            if target.near_misses >= needed {
                target.near_misses = 0;
                target.under_fire = Some(from);
            }
        }
    }

    /// Lands a player's hit of `damage` on `part` of target `target`, shot from `from`: wounds
    /// the body, alerts a surviving enemy, counts a kill and reports the hit.
    fn apply_player_hit(
        &mut self,
        target: u16,
        part: BodyPart,
        damage: u32,
        from: Vec3,
        point: Vec3,
    ) {
        let Some(struck) = self.targets.get_mut(usize::from(target)) else {
            tracing::warn!(target, "shot struck a target with no body, dropped");
            return;
        };
        let was_dead = struck.body.is_dead();
        let report = struck.body.hit(part, damage);
        let is_dead = struck.body.is_dead();
        if struck.enemy.is_some() {
            if !is_dead {
                struck.under_fire = Some(from);
            } else if !was_dead {
                self.kills += 1;
            }
        }
        self.outbox.push(Feedback::Hit {
            target,
            part,
            report,
            point,
        });
    }

    /// Whether a reload may start: none runs, the weapon is not being drawn and the player is not
    /// sprinting.
    fn can_start_reload(&self) -> bool {
        !self.is_reloading() && !self.is_drawing() && !self.sprinting
    }

    fn begin_reload(&mut self) {
        if !self.can_start_reload() {
            return;
        }
        let Some(plan) =
            ReloadPlan::for_firearm(self.loadout.held_weapon(), self.loadout.can_reload())
        else {
            return;
        };
        self.start_reload(plan, ReloadKind::Key);
    }

    /// Starts a reload of `plan`: its first stage begins this tick, and a stage of no ticks is
    /// done in the same tick.
    fn start_reload(&mut self, plan: ReloadPlan, kind: ReloadKind) {
        self.cancel_check();
        let stages = self.handling().stages;
        self.weapon = Weapon::Reloading {
            reload: Reload::start(plan, stages),
            kind,
        };
        let cooldown = self.cooldown;
        self.begin_stage(kind);
        if !self.is_reloading() {
            // Every stage took no ticks: the reload was over at once and the shot's cooldown runs on.
            self.cooldown = cooldown;
        }
    }

    /// Begins the stage the reload is at: its clip plays, or when it takes no ticks it is done
    /// at once.
    fn begin_stage(&mut self, kind: ReloadKind) {
        let Weapon::Reloading { reload, .. } = &mut self.weapon else {
            return;
        };
        let stage = reload.stage();
        let Some(ticks) = NonZeroU32::new(reload.stage_ticks()) else {
            let step = reload.step();
            self.after_step(step, kind);
            return;
        };
        let clip = crate::body::reload_clip(stage);
        if let Some(body) = &mut self.held_body {
            crate::fp_body::play_upper_body_action(&body.model, &mut body.animator, clip, ticks);
        }
    }

    /// Takes what a reload's `step` ended: a finished stage has its effect, the next one
    /// begins, and the last one ends the reload.
    fn after_step(&mut self, step: Step, kind: ReloadKind) {
        match step {
            Step::Running => {}
            Step::StageDone(stage) => {
                if self.apply_stage(stage, kind) {
                    self.begin_stage(kind);
                } else {
                    self.stop_reload();
                }
            }
            Step::Done(stage) => {
                if self.apply_stage(stage, kind) {
                    self.end_reload();
                    // A reload that took time leaves no cooldown behind it.
                    self.cooldown = 0;
                    self.outbox.push(Feedback::ReloadDone);
                } else {
                    self.stop_reload();
                }
            }
        }
    }

    /// The effect of a finished `stage` on the weapon in hand and the loadout; whether the
    /// reload can go on. A seat with no magazine left to take stops it.
    fn apply_stage(&mut self, stage: Stage, kind: ReloadKind) -> bool {
        match stage {
            Stage::Remove => {
                self.loadout.stow_magazine();
                true
            }
            Stage::Seat => match kind {
                ReloadKind::Key => {
                    let Some(slot) = self.loadout.seat_from_rig() else {
                        return false;
                    };
                    if self.loading() == Some(Source::MagazineSlot(slot)) {
                        self.loading = None;
                    }
                    true
                }
                ReloadKind::Hand => self.loadout.seat_staged(),
            },
            Stage::Charge => {
                self.loadout.charge();
                true
            }
        }
    }

    /// Ends the reload under way; a clip still playing plays out. A magazine in hand goes back to
    /// the inventory. The shot cooldown is not touched.
    fn end_reload(&mut self) {
        self.weapon = Weapon::Ready;
        self.loadout.cancel_hand_reload();
    }

    /// Ends the reload under way and drops its clip. Stages done stay done; the running one is
    /// lost and starts over at the next reload.
    fn stop_reload(&mut self) {
        self.end_reload();
        if let Some(body) = &mut self.held_body {
            body.animator.cancel_action();
        }
    }

    /// Cuts the reload under way, if any, as [`Self::stop_reload`].
    fn interrupt_reload(&mut self) {
        if self.is_reloading() {
            self.stop_reload();
        }
    }

    /// The reload under way as a frame draws it, or `None` when none runs.
    #[must_use]
    pub fn reload_view(&self) -> Option<crate::fp_body::ReloadView> {
        match &self.weapon {
            Weapon::Reloading { reload, .. } => Some(crate::fp_body::ReloadView {
                stage: reload.stage(),
                elapsed: reload.elapsed(),
                ticks: reload.stage_ticks(),
            }),
            Weapon::Ready | Weapon::Drawing(_) | Weapon::Checking(_) => None,
        }
    }

    /// The magazine check under way as a frame draws it, or `None` when none runs.
    #[must_use]
    pub fn check_view(&self) -> Option<crate::fp_body::CheckView> {
        match &self.weapon {
            Weapon::Checking(check) => Some(crate::fp_body::CheckView {
                elapsed: check.elapsed(),
                ticks: check.ticks(),
            }),
            Weapon::Ready | Weapon::Drawing(_) | Weapon::Reloading { .. } => None,
        }
    }

    /// Whether a reload of either kind is running.
    pub fn is_reloading(&self) -> bool {
        matches!(self.weapon, Weapon::Reloading { .. })
    }

    /// Whether the weapon just taken in hand is still being drawn.
    fn is_drawing(&self) -> bool {
        matches!(self.weapon, Weapon::Drawing(_))
    }

    /// The numbers of the weapon in hand: its own definition in the config's weapons, else the
    /// config's flat numbers for a weapon the config does not define.
    fn handling(&self) -> Handling {
        let config = self.config();
        match self
            .loadout
            .held_weapon()
            .item()
            .and_then(|item| config.weapons.get(item))
        {
            Some(def) => Handling {
                cooldown: def.cooldown_ticks,
                stages: StageTicks {
                    remove: def.remove_ticks,
                    seat: def.seat_ticks,
                    charge: def.charge_ticks,
                },
                factor: def.muzzle_velocity_factor,
                muzzle: def.muzzle,
                draw: def.draw_ticks,
                fire: def.fire,
                check_ticks: def.check_ticks,
                check_look_at: def.check_look_at,
            },
            None => Handling {
                cooldown: self.cooldown_ticks,
                stages: StageTicks {
                    remove: self.remove_ticks,
                    seat: self.seat_ticks,
                    charge: self.charge_ticks,
                },
                factor: self.muzzle_velocity_factor,
                muzzle: config.muzzle,
                draw: 0,
                fire: FireBehaviour::SemiAuto,
                check_ticks: config.check_ticks,
                check_look_at: config.check_look_at,
            },
        }
    }

    /// Takes the weapon in `slot` in hand, for its draw time. A switch to an empty slot or the
    /// slot already in hand changes nothing. A running reload ends: the old weapon keeps the
    /// magazine it has, and a magazine in hand goes back to the inventory.
    fn switch_weapon(&mut self, slot: WeaponSlot) {
        if !self.loadout.switch_to(slot) {
            return;
        }
        self.interrupt_action();
        self.cooldown = 0;
        match self.handling().draw {
            0 => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
            ticks => self.weapon = Weapon::Drawing(ticks),
        }
    }

    /// Puts the weapon at `from` in the first free slot of its kind, from the inventory or from
    /// the body being looted while it lies within the search reach. A refused equip changes
    /// nothing.
    fn equip(&mut self, from: Source) {
        let remains = self
            .looted_in_reach()
            .and_then(|number| self.bodies.get_mut(&number))
            .map(|dead| &mut dead.remains);
        if let Err(refused) = self
            .loadout
            .equip(remains, from, |id| self.weapon_defs.get(id))
        {
            tracing::debug!(%refused, ?from, "equip refused");
        }
    }

    /// The player's state after the last tick.
    pub fn player(&self) -> CharacterState {
        self.world
            .character(self.player)
            .expect("the sim never removes the player")
    }

    /// Height of the standing eye above the feet, in metres.
    pub fn eye_height(&self) -> f32 {
        self.body.standing.eye_height
    }

    /// Where the player's eye is after the last tick: the upright eye shifted sideways by the
    /// lean.
    pub fn player_eye(&self) -> Vec3 {
        self.leaned_eye(&self.player())
    }

    fn leaned_eye(&self, state: &CharacterState) -> Vec3 {
        state.eye_position() + lean_offset(state.yaw, self.lean.shift(&self.lean_view_tuning()))
    }

    /// The control the player is looking at within [`USE_REACH`], or `None` when none is, a wall
    /// or body is in front of it, or the player is dead.
    pub fn control_in_reach(&self) -> Option<u16> {
        self.sight().control
    }

    /// What a use press would act on: the control in reach, which has priority, else the body in
    /// view.
    pub fn use_target(&self) -> Option<UseTarget> {
        let sight = self.sight();
        sight
            .control
            .map(UseTarget::Control)
            .or(sight.body.map(UseTarget::Body))
    }

    /// The simulation's tuning, as it was built.
    fn config(&self) -> &SimConfig {
        &self.origin.1
    }

    /// The definition of item `id` in the carry config, if it has one.
    pub fn item_def(&self, id: &ItemId) -> Option<&ItemDef> {
        self.config().carry.items.get(id)
    }

    /// The display name of the weapon in hand: its own item's, else the kit's primary weapon's.
    pub fn held_weapon_name(&self) -> &str {
        let item = self
            .loadout
            .held_weapon()
            .item()
            .unwrap_or(&self.config().carry.weapon);
        self.item_def(item)
            .map_or("weapon", |def| def.name.as_str())
    }

    /// The item id of the kit's primary weapon, which names and weighs a weapon that has no item of its own on a screen.
    pub fn weapon_item(&self) -> &ItemId {
        &self.config().carry.weapon
    }

    /// The control and the body the player looks at, from one ray as long as either's reach.
    fn sight(&self) -> Sight {
        let (reach, radius) = (self.config().search_reach, self.config().body_radius);
        let Some((eye, forward, strike)) = self.use_ray(USE_REACH.max(reach)) else {
            return Sight::default();
        };
        let control = strike
            .filter(|strike| strike.distance <= USE_REACH)
            .and_then(|strike| match strike.tag {
                SurfaceTag::Control(index) => Some(index),
                _ => None,
            });
        let end = eye + forward * reach;
        let body = self
            .bodies
            .iter()
            .filter(|(_, dead)| {
                self.within_search_reach(eye, dead.point)
                    && passes_within(eye, end, dead.point, radius)
            })
            .map(|(&number, dead)| (number, (dead.point - eye).dot(forward).max(0.0)))
            .filter(|&(_, along)| strike.is_none_or(|strike| strike.distance >= along - radius))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(number, _)| number);
        Sight { control, body }
    }

    /// Where the player looks from and along, and what the world strikes within `range` of it
    /// on that line; `None` while the player is dead.
    fn use_ray(&self, range: f32) -> Option<(Vec3, Vec3, Option<Strike>)> {
        if self.player_body.is_dead() {
            return None;
        }
        let state = self.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        let eye = self.leaned_eye(&state);
        let strike = self.shot_along(eye, forward, range);
        Some((eye, forward, strike))
    }

    /// The body the player is looking at within the search reach, or `None` when none is, a
    /// wall or control is nearer, or the player is dead.
    pub fn body_in_view(&self) -> Option<u16> {
        self.sight().body
    }

    /// The bodies enemies left, by target number.
    pub fn bodies(&self) -> &BTreeMap<u16, DeadBody> {
        &self.bodies
    }

    /// The number of the body being searched, if a search is under way.
    pub fn searching(&self) -> Option<u16> {
        match self.loot {
            LootState::Searching { body, .. } => Some(body),
            LootState::Idle | LootState::Open { .. } => None,
        }
    }

    /// How far the search under way has come, if one is.
    pub fn search_progress(&self) -> Option<SearchProgress> {
        match self.loot {
            LootState::Searching { left, total, .. } => Some(SearchProgress {
                elapsed: total.saturating_sub(left),
                total,
            }),
            LootState::Idle | LootState::Open { .. } => None,
        }
    }

    /// What the body whose screen is open holds, if any.
    pub fn looted_remains(&self) -> Option<&Remains> {
        self.looting()
            .and_then(|number| self.bodies.get(&number))
            .map(|dead| &dead.remains)
    }

    /// The grade of the enemy whose body is open; `None` when no body is open or the body was
    /// not an enemy's.
    pub fn looted_grade(&self) -> Option<Grade> {
        self.looting()
            .and_then(|number| self.bodies.get(&number))
            .and_then(|dead| dead.grade)
    }

    /// What the open body's remains weigh, in kilograms, summed as the player's load is; `None`
    /// when no body is open.
    ///
    /// # Panics
    /// If the remains hold an item the carry config has no definition of.
    pub fn looted_weight(&self) -> Option<f32> {
        let carry = &self.config().carry;
        self.looted_remains().map(|remains| {
            weigh(remains_items(remains, &carry.weapon), |id| {
                carry.items.get(id)
            })
            .expect("every item the body holds is defined in the carry config")
        })
    }

    /// The number of the body whose screen is open, if any.
    pub fn looting(&self) -> Option<u16> {
        match self.loot {
            LootState::Open { body } => Some(body),
            LootState::Idle | LootState::Searching { .. } => None,
        }
    }

    /// Everything the player carries.
    pub fn loadout(&self) -> &Loadout {
        &self.loadout
    }

    /// Puts `count` of the item `item` in the inventory: empty magazines, full ammo boxes, or
    /// plain items by what the carry definitions say `item` is.
    pub fn give(&mut self, item: &ItemId, count: NonZeroU32) {
        let given = match self.config().carry.items.get(item).map(|def| &def.kind) {
            Some(ItemKind::Magazine(spec)) => Item::Magazine(Magazine::empty(item.clone(), spec)),
            Some(ItemKind::Round(spec)) => Item::AmmoBox(
                AmmoBox::new(item.clone(), spec.box_size, spec)
                    .expect("a round section validated at load has a box size of one or more"),
            ),
            _ => Item::Other(item.clone()),
        };
        for _ in 0..count.get() {
            self.loadout.take_in(given.clone());
        }
        self.outbox.push(Feedback::Given {
            item: item.clone(),
            count,
        });
    }

    /// The player's jog speed in m/s, before a lean or load slows it.
    pub fn max_speed(&self) -> f32 {
        self.move_settings.max_speed
    }

    /// Seconds of sprint the player has left.
    pub fn stamina(&self) -> f32 {
        self.stamina.current()
    }

    /// Whether this tick sprints, by the stamina rules over the `sprint` key, the `movement` the
    /// character gets after stance input, whether a lean is held or still blending out, and
    /// whether the player stands and wants to.
    fn sprint_permitted(&self, sprint: bool, movement: &CharacterCommand, pool: f32) -> bool {
        let intent = SprintIntent {
            held: sprint,
            forward: movement.forward,
            right: movement.right,
            leaning: self.leaning_held || self.lean.amount() != 0.0,
            standing: self.stance_input.intent.wants() == Posture::Standing && self.is_standing(),
        };
        self.stamina.may_sprint(pool, &intent)
    }

    /// What the player carries, can carry and is slowed by, worked out from the loadout and the
    /// held lean in one pass. Derived on every call and never stored (ADR-0041); a caller
    /// needing several of its values takes one sheet and reads them all from it.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn carry_sheet(&self) -> CarrySheet {
        let carry = &self.config().carry;
        let load_kg = load(&self.loadout, &carry.weapon, |id| carry.items.get(id))
            .expect("every item the player holds is defined in the carry config");
        let mut contributions = equipment_contributions(&self.loadout, |id| carry.items.get(id))
            .expect("every worn item is defined in the carry config");
        let capacity = resolve(
            Stat::CarryCapacity,
            carry.player.baseline(Stat::CarryCapacity),
            0.0,
            &contributions,
        );
        let state = load_state(load_kg, capacity, &carry.player.thresholds);
        contributions.extend(load_contributions(state, carry.player.slowed_scale));
        if self.leaning_held {
            contributions.push(Contribution {
                source: SourceLabel::Stance,
                stat: Stat::MovementSpeed,
                verb: Verb::Scale(self.lean_tuning.speed_factor),
            });
        }
        if let Some(factor) = self
            .stance_tuning
            .speed_factor(posture(self.player().stance))
        {
            contributions.push(Contribution {
                source: SourceLabel::Stance,
                stat: Stat::MovementSpeed,
                verb: Verb::Scale(factor),
            });
        }
        CarrySheet {
            load_kg,
            capacity,
            state,
            contributions,
            player: carry.player.clone(),
        }
    }

    /// Everything the player carries and wears, in kilograms, as it stands now.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn load_kg(&self) -> f32 {
        self.carry_sheet().load_kg
    }

    /// The player's resolved `stat`, from what they wear, carry and hold now.
    pub fn stat(&self, stat: Stat) -> f32 {
        self.carry_sheet().stat(stat)
    }

    /// How far load has taken the player's capability.
    pub fn load_state(&self) -> LoadState {
        self.carry_sheet().state
    }

    /// Every contribution to the player's stats now, from equipment, load and stance.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn stat_contributions(&self) -> Vec<Contribution> {
        self.carry_sheet().contributions
    }

    /// The half-angle in radians of the cone the player's next shot leaves in.
    ///
    /// The cone is scaled by the stance the body last came to rest in, so it tightens once a
    /// stance leg has settled, never ahead of it, and a leg turned back never tightens it.
    pub fn player_spread(&self) -> f32 {
        self.accuracy
            .spread(self.settled_stance, &self.accuracy_tuning)
    }

    /// How far shots have kicked the player's view up after the last tick, in radians.
    pub fn player_kick(&self) -> f32 {
        self.kick.radians()
    }

    /// The stance the player's stance keys ask for, as of the last tick: the target, not the
    /// body's current stance.
    pub fn player_stance(&self) -> Posture {
        self.stance_input.intent.wants()
    }

    /// How far the player leans after the last tick.
    pub fn player_lean(&self) -> Lean {
        self.lean
    }

    /// The player's hit volumes as they stand now, posed for the stance and leaned, in
    /// [`BodyPart::ALL`] order and the body frame around the capsule centre.
    pub fn player_hit_volumes(&self) -> &[HitVolume] {
        &self.leaned_volumes
    }

    /// What a full lean looks like and how it blends.
    pub fn lean_tuning(&self) -> &LeanTuning {
        &self.lean_tuning
    }

    /// When the player's held body walks and how far it pitches with the view.
    pub fn held_body_tuning(&self) -> &HeldBodyTuning {
        &self.held_body_tuning
    }

    pub fn rifle(&self) -> &Firearm {
        self.loadout.rifle()
    }

    /// What a check of the weapon in hand reads now: its magazine's band, pips and rounds, and
    /// whether a round is chambered.
    pub fn magazine_reading(&self) -> MagazineReading {
        let held = self.loadout.held_weapon();
        MagazineReading::of(held.magazine(), held.is_chambered())
    }

    /// The rig the player reloads from.
    pub fn rig(&self) -> &Rig {
        self.loadout.rig()
    }

    /// The body of dummy `target`, or `None` if there is no such dummy.
    pub fn dummy_body(&self, target: u16) -> Option<&Body> {
        self.targets[..self.dummy_count]
            .get(usize::from(target))
            .map(|dummy| &dummy.body)
    }

    /// A sim started from `arena` as [`Self::start`] does, except that with [`Start::Empty`]
    /// no enemy stands at the markers; a restart rebuilds through the same `start`.
    pub fn with_start(arena: Arc<Arena>, config: SimConfig, start: Start) -> Self {
        let spawns = Spawns {
            player: arena.player_spawn,
            dummies: arena.dummy_spawns.clone(),
            enemies: match start {
                Start::AtMarkers => arena.enemy_spawns.clone(),
                Start::Empty => Vec::new(),
            },
            markers: arena.enemy_spawns.clone(),
            route: arena.route.clone(),
            covers: arena.covers.clone(),
            nav: Arc::clone(&arena.nav),
            bounds: arena.flight_bounds(),
            player_model: None,
            player_gaits: None,
            enemy_model: None,
            enemy_gaits: None,
        };
        Self::assemble(arena.physics_world(), spawns, config)
    }

    /// Adds one enemy of `grade` at enemy spawn marker `marker`, set up like a marker-start
    /// enemy.
    ///
    /// # Errors
    /// If there is no such marker, a character stands on it, or the new enemy's target number
    /// does not fit a `u16`.
    pub fn spawn_enemy(&mut self, marker: usize, grade: Grade) -> Result<(), SpawnError> {
        self.spawn_group(marker, &[grade])
    }

    /// Adds one group of enemies, one per entry of `grades`, standing at enemy spawn marker
    /// `marker`: the first on the marker, the rest on the formation ring around it, the four
    /// axis points at 1.2 m first and then the diagonals. Only points a path from the marker
    /// reaches and that are clear of every living character by two hull radii are taken, in
    /// that order. Members get the next target numbers, the first of the group being member 0.
    ///
    /// # Errors
    /// [`SpawnError::UnknownMarker`] or [`SpawnError::OccupiedMarker`] as for
    /// [`Self::spawn_enemy`]; [`SpawnError::NoRoomForGroup`] when fewer clear points than
    /// `grades` has entries exist, in which case nobody is spawned;
    /// [`SpawnError::TooManyTargets`] when the members cannot all be numbered.
    pub fn spawn_group(&mut self, marker: usize, grades: &[Grade]) -> Result<(), SpawnError> {
        let centre = *self
            .origin
            .0
            .markers
            .get(marker)
            .ok_or(SpawnError::UnknownMarker { marker })?;
        let mut occupants = self.occupant_positions();
        if !self.marker_is_free(centre, &occupants) {
            return Err(SpawnError::OccupiedMarker { marker });
        }
        if grades.is_empty() {
            return Ok(());
        }
        u16::try_from(self.targets.len() + grades.len() - 1)
            .map_err(|_| SpawnError::TooManyTargets)?;
        let mut places = vec![centre];
        occupants.push(centre);
        for offset in formation_ring() {
            if places.len() == grades.len() {
                break;
            }
            let point = centre + offset;
            if self.marker_is_free(point, &occupants) && self.reaches(centre, point) {
                places.push(point);
                occupants.push(point);
            }
        }
        if places.len() < grades.len() {
            return Err(SpawnError::NoRoomForGroup { marker });
        }
        let first = self.targets.len();
        let members = (first..first + grades.len())
            .zip(grades)
            .map(|(index, &grade)| (MemberId(target_number(index)), grade))
            .collect();
        let group = self.groups.add(members);
        for (&grade, &place) in grades.iter().zip(&places) {
            let mut target = new_target(
                &mut self.world,
                self.targets.len(),
                place,
                Some((&self.route, grade, group)),
                self.origin.1.body,
                self.body,
            );
            target.animator = enemy_animator_for(
                self.origin.0.enemy_model.as_deref(),
                target_number(self.targets.len()),
            );
            self.targets.push(target);
        }
        // Index the new hit volumes so the next tick's rays can strike them.
        self.world.step(SETTLE_DT);
        Ok(())
    }

    /// Whether a path from `from` ends within the arrive radius of `point`.
    fn reaches(&self, from: Vec3, point: Vec3) -> bool {
        path_reaches(
            &self.nav,
            &self.world,
            self.enemy.arrive_radius,
            from,
            point,
        )
    }

    /// Enemy spawn markers, ascending, with no living character within two capsule radii.
    pub fn free_enemy_spawns(&self) -> Vec<usize> {
        let occupants = self.occupant_positions();
        self.origin
            .0
            .markers
            .iter()
            .enumerate()
            .filter(|(_, marker)| self.marker_is_free(**marker, &occupants))
            .map(|(index, _)| index)
            .collect()
    }

    /// Positions of the living characters, the player included.
    fn occupant_positions(&self) -> Vec<Vec3> {
        self.targets
            .iter()
            .filter_map(|target| target.handle)
            .chain([self.player])
            .filter_map(|handle| self.world.character(handle))
            .map(|state| state.position)
            .collect()
    }

    /// Whether no occupant stands within two hull radii of `marker`, measured on the ground plane.
    fn marker_is_free(&self, marker: Vec3, occupants: &[Vec3]) -> bool {
        let clearance = 2.0 * self.body.standing.hull.radius;
        occupants.iter().all(|position| {
            Vec2::new(position.x - marker.x, position.z - marker.z).length() >= clearance
        })
    }

    /// The hull and eye the player and every target were built with.
    pub fn character_body(&self) -> &CharacterBody {
        &self.body
    }

    /// Enemies still in the world.
    pub fn enemies_alive(&self) -> usize {
        self.targets[self.dummy_count..]
            .iter()
            .filter(|enemy| enemy.handle.is_some())
            .count()
    }

    /// Enemies the player's shots have killed since the sim was built or last restarted.
    pub fn kills(&self) -> u32 {
        self.kills
    }

    /// Applies a lethal hit to enemy `index` (enemy order) as a player's shot would.
    #[cfg(test)]
    pub(crate) fn kill_enemy(&mut self, index: usize) {
        let target = u16::try_from(self.dummy_count + index).expect("target numbers fit a u16");
        let from = self.player().position;
        self.apply_player_hit(target, BodyPart::Torso, 1_000_000, from, from);
    }

    /// Every round's path over the last tick: those stepped, then those fired.
    #[must_use]
    pub fn round_traces(&self) -> &[RoundTrace] {
        &self.traces
    }

    /// The player's rounds still in the air, in the order they were fired.
    #[cfg(test)]
    pub(crate) fn rounds_in_flight(&self) -> &[RoundInFlight] {
        &self.rounds
    }

    /// Kills the player outright.
    #[cfg(test)]
    pub(crate) fn kill_player(&mut self) {
        self.player_body.hit(BodyPart::Torso, 1_000_000);
    }

    /// A sim started from `arena`: the player, one dummy per dummy spawn and one enemy per enemy
    /// spawn, numbered dummies first. Every enemy starts facing its nearest waypoint.
    ///
    /// # Panics
    /// If the arena has an enemy spawn but no route, or more targets than a `u16` can number.
    pub fn start(arena: Arc<Arena>, config: SimConfig) -> Self {
        Self::with_start(arena, config, Start::AtMarkers)
    }

    pub fn player_body(&self) -> &Body {
        &self.player_body
    }

    /// The most health the player's body can hold.
    pub fn player_max_health(&self) -> u32 {
        self.player_max_health
    }

    /// Enemies the arena spawned, dead ones included.
    pub fn enemy_count(&self) -> usize {
        self.targets.len() - self.dummy_count
    }

    /// The body of enemy `index` (arena order), dead or alive, or `None` if there is no such enemy.
    pub fn enemy_body(&self, index: usize) -> Option<&Body> {
        self.targets
            .get(self.dummy_count + index)
            .map(|enemy| &enemy.body)
    }

    /// The grade enemy `index` (enemy order) was spawned with, dead or alive, or `None` if
    /// there is no such enemy.
    pub fn enemy_grade(&self, index: usize) -> Option<Grade> {
        self.targets
            .get(self.dummy_count + index)?
            .enemy
            .map(|enemy| enemy.grade)
    }

    /// The grade enemy `index` (enemy order) fights as after the last tick, its base grade
    /// lifted by its leader; `None` if there is no such enemy.
    #[cfg(test)]
    pub(crate) fn enemy_effective(&self, index: usize) -> Option<Grade> {
        self.targets
            .get(self.dummy_count + index)?
            .enemy
            .map(|enemy| enemy.effective)
    }

    /// The leader grade enemy `index` was lifted under after the last tick, or `None` when it
    /// has no lift or there is no such enemy.
    #[cfg(test)]
    pub(crate) fn enemy_lift(&self, index: usize) -> Option<Grade> {
        self.targets
            .get(self.dummy_count + index)?
            .enemy
            .and_then(|enemy| enemy.lift)
    }

    /// Enemy `index`'s character after the last tick, or `None` if there is no such enemy or it
    /// died and was removed from the world.
    pub fn enemy_state(&self, index: usize) -> Option<CharacterState> {
        let handle = self.targets.get(self.dummy_count + index)?.handle?;
        self.world.character(handle)
    }

    /// Feedback produced and not yet drained.
    pub fn pending_feedback(&self) -> &[Feedback] {
        &self.outbox
    }

    /// Takes all pending feedback, oldest first.
    pub fn drain_feedback(&mut self) -> Vec<Feedback> {
        std::mem::take(&mut self.outbox)
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use moho_physics::CharacterCommand;

    use super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{
        DT, arena_on, arena_with, arena_with_controls, flat_floor, foreign_mag, long_floor, mag,
        rifle_from, room, run_until_hit, run_until_settled, set_round_damage, test_config,
    };

    fn rifle_with(rounds: u32) -> Firearm {
        rifle_from(mag(30, rounds))
    }

    fn part_of(volume: &HitVolume) -> BodyPart {
        match SurfaceTag::try_from(volume.tag).expect("a body volume carries a body tag") {
            SurfaceTag::Part { part, .. } | SurfaceTag::Player(part) => part,
            other @ (SurfaceTag::World | SurfaceTag::Control(_)) => {
                panic!("not a body part: {other:?}")
            }
        }
    }

    #[test]
    fn body_volumes_fit_inside_the_hull() {
        const HALF_LENGTH: f32 = 0.915;
        const RADIUS: f32 = 0.405;
        const TOLERANCE: f32 = 1e-4;
        let sets = [
            ("player", player_hit_volumes()),
            ("dummy", dummy_hit_volumes(0)),
        ];

        for (who, volumes) in sets {
            let mut legs = 0;
            let mut head_bottom = f32::MAX;
            let mut torso_top = f32::MIN;
            for volume in &volumes {
                assert_eq!(
                    volume.rotation,
                    Quat::IDENTITY,
                    "{who}: boxes are axis aligned"
                );
                let (centre, half) = (volume.offset, volume.half_extents);
                assert!(
                    centre.x.abs() + half.x <= RADIUS + TOLERANCE
                        && centre.z.abs() + half.z <= RADIUS + TOLERANCE,
                    "{who}: {volume:?} sticks out of the {RADIUS} m radius"
                );
                assert!(
                    centre.y + half.y <= HALF_LENGTH + TOLERANCE,
                    "{who}: {volume:?} rises above the {HALF_LENGTH} m half length"
                );
                assert!(
                    centre.y - half.y >= -HALF_LENGTH - TOLERANCE,
                    "{who}: {volume:?} sinks below the feet"
                );
                match part_of(volume) {
                    BodyPart::Head => head_bottom = centre.y - half.y,
                    BodyPart::Torso => torso_top = centre.y + half.y,
                    BodyPart::LeftLeg | BodyPart::RightLeg => {
                        legs += 1;
                        let bottom = centre.y - half.y;
                        assert!(
                            (bottom + HALF_LENGTH).abs() <= TOLERANCE,
                            "{who}: a leg ends at {bottom}, not at the feet (-{HALF_LENGTH})"
                        );
                    }
                    BodyPart::LeftArm | BodyPart::RightArm => {}
                }
            }
            assert_eq!(legs, 2, "{who}: both legs have a volume");
            assert!(
                (head_bottom - torso_top).abs() <= TOLERANCE,
                "{who}: the head ({head_bottom}) sits directly on the torso ({torso_top})"
            );
        }
    }

    fn empty_rig(slots: u32) -> Rig {
        Rig::new(
            ItemId::new("test_rig"),
            &crate::test_support::rig_spec(slots),
        )
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn pull() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn reload() -> SearchlightCommand {
        SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        }
    }

    fn check() -> SearchlightCommand {
        SearchlightCommand {
            check: true,
            ..SearchlightCommand::default()
        }
    }

    fn arena_sim(rifle: Firearm, spares: Vec<Magazine>) -> SearchlightSim {
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], test_config(rifle, spares))
    }

    /// Ticks once per command in `script`, draining feedback after each tick.
    fn run(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Vec<Feedback>> {
        script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                sim.drain_feedback()
            })
            .collect()
    }

    fn fired_on(ticks: &[Vec<Feedback>]) -> Vec<usize> {
        ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::Fired))
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn player_starts_at_the_arena_spawn() {
        let spawn = Vec3::new(3.0, 0.0, -2.0);

        let sim = SearchlightSim::new(flat_floor(), spawn, &[], test_config(rifle_with(5), vec![]));

        let at = sim.player().position;
        assert!(
            (at.x - spawn.x).abs() < 1e-3 && (at.z - spawn.z).abs() < 1e-3,
            "{at:?}"
        );
        assert!((at.y - (spawn.y + STAND_HEIGHT)).abs() < 1e-3, "{at:?}");
    }

    #[test]
    fn the_configured_gravity_reaches_the_world() {
        let mut config = test_config(rifle_with(5), vec![]);
        config.gravity = 20.32;

        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        assert_eq!(sim.world.gravity(), 20.32);
    }

    #[test]
    fn player_cannot_walk_out_of_the_arena() {
        for turns in 0..4 {
            let yaw = FRAC_PI_2 * turns as f32;
            let mut sim =
                SearchlightSim::new(room(), Vec3::ZERO, &[], test_config(rifle_with(5), vec![]));
            let walk = |yaw_delta| SearchlightCommand {
                movement: CharacterCommand {
                    forward: 1.0,
                    yaw_delta,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            };

            sim.tick(&walk(yaw), DT);
            for _ in 0..480 {
                sim.tick(&walk(0.0), DT);
            }

            let at = sim.player().position;
            assert!(
                at.x.abs() <= 10.0 && at.z.abs() <= 10.0,
                "turn {turns}: left the room at {at:?}"
            );
            let heading = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            assert!(
                at.dot(heading) > 8.0,
                "turn {turns}: never reached the wall, at {at:?}"
            );
        }
    }

    /// A sim over a flat floor with `boxes` as walls and `controls` as next-wave posts, the
    /// player at the origin facing +Z and no enemies.
    fn control_sim(boxes: &[(Vec3, Vec3)], controls: &[(Vec3, Vec3)]) -> SearchlightSim {
        let arena = arena_with_controls(boxes, Vec3::ZERO, &[], &[], controls);
        SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
    }

    /// Like [`control_sim`] with a dummy standing on `dummy`.
    fn control_sim_with_dummy(controls: &[(Vec3, Vec3)], dummy: Vec3) -> SearchlightSim {
        let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], controls);
        let arena = Arc::new(Arena {
            dummy_spawns: vec![dummy],
            ..(*arena).clone()
        });
        SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
    }

    /// A post 0.6 m wide and 2 m tall whose near face is `distance` m in front of the origin.
    fn post_at(distance: f32) -> (Vec3, Vec3) {
        (
            Vec3::new(-0.3, 0.0, distance),
            Vec3::new(0.3, 2.0, distance + 0.4),
        )
    }

    /// A post just behind the player at the origin.
    fn post_behind() -> (Vec3, Vec3) {
        (Vec3::new(-0.3, 0.0, -1.4), Vec3::new(0.3, 2.0, -1.0))
    }

    fn turning(yaw_delta: f32, pitch_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta,
                pitch_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn a_control_in_view_and_reach_is_found() {
        let mut sim = control_sim(&[], &[post_behind(), post_at(1.0)]);

        sim.tick(&idle(), DT);

        assert_eq!(sim.control_in_reach(), Some(1));
    }

    #[test]
    fn a_control_out_of_view_is_not_found() {
        let mut sim = control_sim(&[], &[post_at(1.0)]);
        let mut looking_up = control_sim(&[], &[post_at(1.0)]);
        sim.tick(&idle(), DT);
        let in_view = sim.control_in_reach();

        sim.tick(&turning(std::f32::consts::PI, 0.0), DT);
        looking_up.tick(&turning(0.0, 1.0), DT);

        assert_eq!(in_view, Some(0));
        assert_eq!(sim.control_in_reach(), None, "facing away");
        assert_eq!(looking_up.control_in_reach(), None, "looking over it");
    }

    #[test]
    fn a_control_beyond_reach_is_not_found() {
        let mut near = control_sim(&[], &[post_at(1.9)]);
        let mut far = control_sim(&[], &[post_at(2.1)]);

        near.tick(&idle(), DT);
        far.tick(&idle(), DT);

        assert_eq!(near.control_in_reach(), Some(0));
        assert_eq!(far.control_in_reach(), None);
    }

    #[test]
    fn a_control_behind_a_wall_is_not_found() {
        let wall = (Vec3::new(-2.0, 0.0, 0.8), Vec3::new(2.0, 4.0, 0.9));
        let mut open = control_sim(&[], &[post_at(1.2)]);
        let mut walled = control_sim(&[wall], &[post_at(1.2)]);

        open.tick(&idle(), DT);
        walled.tick(&idle(), DT);

        assert_eq!(open.control_in_reach(), Some(0));
        assert_eq!(walled.control_in_reach(), None);
    }

    #[test]
    fn a_body_in_front_of_a_control_blocks_it() {
        let mut open = control_sim(&[], &[post_at(1.6)]);
        let mut blocked = control_sim_with_dummy(&[post_at(1.6)], Vec3::new(0.0, 0.0, 1.0));
        open.tick(&idle(), DT);
        blocked.tick(&idle(), DT);

        assert_eq!(open.control_in_reach(), Some(0));
        assert_eq!(blocked.control_in_reach(), None);
    }

    #[test]
    fn a_dead_player_finds_no_control() {
        let mut sim = control_sim(&[], &[post_at(1.0)]);
        sim.tick(&idle(), DT);
        let alive = sim.control_in_reach();

        sim.kill_player();
        sim.tick(&idle(), DT);

        assert_eq!(alive, Some(0));
        assert_eq!(sim.control_in_reach(), None);
    }

    #[test]
    fn a_shot_at_a_control_damages_nothing() {
        let behind_the_post = Vec3::new(0.0, 0.0, 4.0);
        let mut open = control_sim_with_dummy(&[], behind_the_post);
        let mut shielded = control_sim_with_dummy(&[post_at(1.0)], behind_the_post);
        let health = shielded.dummy_body(0).expect("a dummy stands").health();
        let player_health = shielded.player_body().health();

        let open_feedback = run_until_hit(&mut open, &pull());
        let shielded_feedback = run_until_settled(&mut shielded, &pull());

        let is_hit = |feedback: &Feedback| matches!(feedback, Feedback::Hit { .. });
        assert!(
            open_feedback.iter().any(is_hit),
            "the dummy is shootable without the post: {open_feedback:?}"
        );
        assert!(shielded_feedback.contains(&Feedback::Fired));
        assert!(
            !shielded_feedback.iter().any(is_hit),
            "{shielded_feedback:?}"
        );
        assert_eq!(
            shielded.dummy_body(0).expect("a dummy stands").health(),
            health
        );
        assert_eq!(shielded.player_body().health(), player_health);
        assert_eq!(shielded.kills(), 0);
    }

    #[test]
    fn trigger_pulls_spend_rounds_and_report_dry() {
        let mut sim = arena_sim(rifle_with(3), vec![]);
        let spaced = [pull(), idle(), idle()];
        let script: Vec<SearchlightCommand> = spaced.iter().cycle().take(10).copied().collect();

        let ticks = run(&mut sim, &script);

        let flat: Vec<Feedback> = ticks.into_iter().flatten().collect();
        assert_eq!(
            &flat[..4],
            [
                Feedback::Fired,
                Feedback::Fired,
                Feedback::Fired,
                Feedback::Dry
            ]
        );
        assert_eq!(flat.len(), 4);
        assert!(!sim.rifle().is_chambered());
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 0);
    }

    #[test]
    fn a_dry_pull_does_not_delay_the_next_one() {
        let mut sim = arena_sim(rifle_with(0), vec![]);

        let ticks = run(&mut sim, &[pull(), pull()]);

        assert_eq!(ticks, [vec![Feedback::Dry], vec![Feedback::Dry]]);
    }

    #[test]
    fn the_cooldown_blocks_a_pull_until_its_ticks_pass() {
        let mut sim = arena_sim(rifle_with(30), vec![]);

        let ticks = run(&mut sim, &[pull(), pull(), pull(), pull(), pull()]);

        assert_eq!(fired_on(&ticks), [0, 3]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 27);
    }

    #[test]
    fn a_blocked_pull_is_neither_fired_nor_dry() {
        let mut sim = arena_sim(rifle_with(30), vec![]);

        let ticks = run(&mut sim, &[pull(), pull()]);

        assert_eq!(ticks[1], []);
    }

    #[test]
    fn checking_the_magazine_reports_its_level() {
        let mut rifle = rifle_from(mag(30, 1));
        rifle.remove_magazine();
        rifle
            .seat(mag(30, 30))
            .expect("the test magazine fits the open well");
        let mut sim = arena_sim(rifle, vec![]);

        let full = run(&mut sim, &looked_at_check());
        let after_shot = run(
            &mut sim,
            &[pull(), idle(), idle(), check(), idle(), idle(), idle()],
        );

        assert_eq!(
            full.last().expect("the check ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 30)),
                true
            ))]
        );
        assert_eq!(
            after_shot.last().expect("seven ticks ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 29)),
                true
            ))]
        );
    }

    /// A check press and the idle ticks up to and including the look tick of the test config.
    fn looked_at_check() -> Vec<SearchlightCommand> {
        let mut script = vec![check()];
        script.extend(std::iter::repeat_n(
            idle(),
            crate::test_support::TEST_CHECK_LOOK_TICK as usize,
        ));
        script
    }

    #[test]
    fn checking_an_empty_magazine_reports_empty_without_spending_anything() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(&mut sim, &looked_at_check());

        assert_eq!(
            ticks.last().expect("the check ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 0)),
                true
            ))]
        );
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn checking_a_magazine_fired_dry_reports_an_empty_chamber() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(
            &mut sim,
            &[pull(), idle(), idle(), check(), idle(), idle(), idle()],
        );

        assert!(!sim.rifle().is_chambered());
        assert_eq!(
            ticks.last().expect("seven ticks ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 0)),
                false
            ))]
        );
    }

    fn charging_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        reload_ticks: u32,
        charge_ticks: u32,
    ) -> SearchlightSim {
        let mut config = test_config(rifle, spares);
        config.remove_ticks = reload_ticks / 2;
        config.seat_ticks = reload_ticks - reload_ticks / 2;
        config.charge_ticks = charge_ticks;
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn reload_wait_pull(idles: usize) -> Vec<SearchlightCommand> {
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(idle(), idles));
        script.push(pull());
        script
    }

    #[test]
    fn the_rifle_cannot_fire_while_reloading() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(pull(), 13));
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert!(
            fired_on(&ticks).is_empty(),
            "fired during a reload of an empty chamber"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "dry feedback during the reload"
        );
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 29);
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 0))]);
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn a_pull_during_a_chambered_reload_stops_it_and_fires() {
        let mut sim = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(pull(), 9));
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert_eq!(
            fired_on(&ticks),
            [1, 4, 7],
            "a 3-tick cooldown between shots"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "no dry click"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "the reload never finished"
        );
        assert_eq!(sim_rounds(&sim), (true, 6));
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
        assert_eq!(sim.loadout().inventory(), []);
    }

    #[test]
    fn a_tactical_reload_ends_on_exactly_the_reload_tick() {
        let mut early = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);

        let before = run(&mut early, &reload_wait_pull(8));
        let after = run(&mut on_time, &reload_wait_pull(9));

        assert_eq!(
            before[..9],
            vec![vec![]; 9][..],
            "nothing ends before the reload tick"
        );
        assert_eq!(
            before[9],
            [Feedback::Fired],
            "a pull before the end stops the reload and fires the chambered round"
        );
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(sim_rounds(&on_time), (true, 29));
    }

    fn sim_rounds(sim: &SearchlightSim) -> (bool, u32) {
        (
            sim.rifle().is_chambered(),
            sim.rifle().magazine().unwrap().rounds(),
        )
    }

    #[test]
    fn an_empty_chamber_reload_ends_after_reload_plus_charge_ticks() {
        let mut early = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);

        let before = run(&mut early, &reload_wait_pull(12));
        let after = run(&mut on_time, &reload_wait_pull(13));

        assert!(before.iter().flatten().next().is_none(), "{before:?}");
        assert_eq!(after[..14], vec![vec![]; 14][..]);
        assert_eq!(after[14], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(sim_rounds(&on_time), (true, 28));
    }

    #[test]
    fn a_chambered_round_with_an_empty_magazine_reloads_tactically() {
        let mut early = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
        assert_eq!(sim_rounds(&early), (true, 0));

        let before = run(&mut early, &reload_wait_pull(8));
        let after = run(&mut on_time, &reload_wait_pull(9));

        assert_eq!(before[..9], vec![vec![]; 9][..]);
        assert_eq!(
            before[9],
            [Feedback::Fired],
            "the chambered round fires and stops the reload"
        );
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn an_empty_chamber_pays_the_charge_even_with_an_empty_spare() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 0)], 10, 4);
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..14], vec![vec![]; 14][..]);
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim_rounds(&sim), (false, 0));
    }

    #[test]
    fn an_instant_reload_still_charges_on_an_empty_chamber() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], 0, 4);
        let mut script = vec![reload()];
        script.extend([idle(); 3]);
        script.push(pull());

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..4], vec![vec![]; 4][..]);
        assert_eq!(ticks[4], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn an_overlong_reload_plus_charge_saturates_instead_of_wrapping() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], u32::MAX, 1);

        let ticks = run(&mut sim, &[reload(), idle(), pull()]);

        assert!(ticks.iter().all(Vec::is_empty), "{ticks:?}");
    }

    #[test]
    fn an_instant_reload_completes_at_once_on_a_chambered_round() {
        let mut sim = charging_sim(rifle_with(10), vec![mag(30, 30)], 0, 4);

        let ticks = run(&mut sim, &[reload()]);

        assert_eq!(ticks, [vec![Feedback::ReloadDone]]);
    }

    #[test]
    fn the_reload_ends_on_exactly_the_configured_tick() {
        let mut early = arena_sim(rifle_with(10), vec![mag(30, 30)]);
        let mut on_time = arena_sim(rifle_with(10), vec![mag(30, 30)]);
        let wait = |ticks| {
            let mut script = vec![reload()];
            script.extend(std::iter::repeat_n(idle(), ticks));
            script.push(pull());
            script
        };

        let before = run(&mut early, &wait(8));
        let after = run(&mut on_time, &wait(9));

        assert_eq!(before[..9], vec![vec![]; 9][..]);
        assert_eq!(
            fired_on(&before),
            [9],
            "a pull before the end stops the reload and fires the chambered round"
        );
        assert_eq!(fired_on(&after), [10]);
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn reloading_with_an_empty_rig_starts_no_reload() {
        let cases = [
            (rifle_with(10), Feedback::Fired, (true, 8)),
            (rifle_with(0), Feedback::Dry, (false, 0)),
        ];
        for (rifle, pulled, rounds) in cases {
            for free_slots in [0, 3] {
                let chambered = rifle.is_chambered();
                let mut config = test_config(rifle.clone(), vec![]);
                config.remove_ticks = 5;
                config.seat_ticks = 5;
                config.charge_ticks = 4;
                config.loadout = Loadout::new(rifle.clone(), empty_rig(free_slots));
                let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
                let mut script = vec![reload(), pull()];
                script.extend([idle(); 14]);

                let ticks = run(&mut sim, &script);

                let label = format!("chambered {chambered}, {free_slots} free slots");
                assert_eq!(ticks[0], [], "{label}");
                assert_eq!(ticks[1], std::slice::from_ref(&pulled), "{label}");
                assert!(ticks[2..].iter().all(Vec::is_empty), "{label}: {ticks:?}");
                assert_eq!(sim_rounds(&sim), rounds, "{label}");
                assert_eq!(sim.rig().magazines().count(), 0, "{label}");
            }
        }
    }

    #[test]
    fn a_rig_holding_only_magazines_of_another_well_starts_no_reload() {
        let mut sim = charging_sim(rifle_with(10), vec![foreign_mag(30, 30)], 10, 4);
        let mut script = vec![reload(), pull()];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[0], []);
        assert_eq!(ticks[1], [Feedback::Fired]);
        assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(sim_rounds(&sim), (true, 8));
        assert_eq!(sim.rig().slots(), [Some(foreign_mag(30, 30))]);
    }

    #[test]
    fn a_finished_reload_puts_the_empty_magazine_in_the_inventory() {
        let mut sim = arena_sim(rifle_with(1), vec![mag(30, 30)]);

        let mid = run(&mut sim, &[reload(), idle(), idle(), idle(), idle()]);
        let held_mid_reload = (
            sim.rifle().magazine().cloned(),
            sim.rig().slots().to_vec(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &[idle(); 6]);

        assert!(mid.iter().all(Vec::is_empty), "{mid:?}");
        assert_eq!(
            held_mid_reload.0, None,
            "the remove took the old magazine out"
        );
        assert_eq!(held_mid_reload.1, [Some(mag(30, 30))]);
        assert_eq!(
            held_mid_reload.2,
            [Item::Magazine(mag(30, 0))],
            "the old magazine is in the inventory at the end of the remove"
        );
        assert!(rest[..5].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[5], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the empty magazine went to the inventory, not back to its slot"
        );
    }

    #[test]
    fn a_shot_at_a_dummy_part_damages_that_part_and_reports_it() {
        let parts = [
            (BodyPart::Head, Some((100 - 30, 50 - 30, 60, 60))),
            (BodyPart::Torso, Some((100 - 30, 50, 60, 60))),
            (BodyPart::LeftLeg, Some((100 - 30, 50, 60, 60 - 30))),
        ];
        for (part, expected) in parts {
            let tag = SurfaceTag::Part { target: 0, part };
            let volume = dummy_hit_volumes(0)
                .into_iter()
                .find(|v| v.tag == tag.into())
                .expect("a volume per part");
            let mut config = test_config(rifle_with(5), vec![]);
            crate::test_support::muzzle_on_the_eye_axis(&mut config);
            crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
            let mut sim = SearchlightSim::new(
                flat_floor(),
                Vec3::new(volume.offset.x, 0.0, 0.0),
                &[Vec3::new(0.0, 0.0, 8.0)],
                config,
            );

            let feedback = run_until_hit(&mut sim, &pull());

            let hit = feedback
                .iter()
                .find_map(|fb| match fb {
                    Feedback::Hit {
                        target,
                        part,
                        report,
                        ..
                    } => Some((*target, *part, *report)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{part:?}: no hit in {feedback:?}"));
            assert_eq!((hit.0, hit.1), (0, part));
            assert_eq!((hit.2.part, hit.2.damage), (part, 30));
            let body = sim.dummy_body(0).expect("dummy 0 exists");
            let (health, head, left_arm, left_leg) = (
                body.health(),
                body.status(BodyPart::Head),
                body.status(BodyPart::LeftArm),
                body.status(BodyPart::LeftLeg),
            );
            let (eh, ehead, earm, eleg) = expected.expect("listed");
            assert_eq!(health, eh, "{part:?}");
            assert_eq!(head, Some(ehead), "{part:?}");
            assert_eq!(left_arm, Some(earm), "{part:?}");
            assert_eq!(left_leg, Some(eleg), "{part:?}");
            assert_eq!(body.status(BodyPart::Torso), None);
            assert!(feedback.contains(&Feedback::Fired));
        }
    }

    #[test]
    fn a_shot_over_a_dummy_reports_fired_and_no_hit() {
        let torso = SurfaceTag::Part {
            target: 0,
            part: BodyPart::Torso,
        };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == torso.into())
            .expect("a torso volume");
        let mut config = test_config(rifle_with(5), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y + 5.0);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(volume.offset.x, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );

        let feedback = run_until_settled(&mut sim, &pull());

        assert_eq!(feedback, [Feedback::Fired]);
        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 100);
    }

    #[test]
    fn an_unknown_dummy_has_no_body() {
        let sim = arena_sim(rifle_with(5), vec![]);

        assert!(sim.dummy_body(0).is_none());
    }

    #[test]
    fn drained_feedback_is_not_reported_again() {
        let mut sim = arena_sim(rifle_with(5), vec![]);
        sim.tick(&pull(), DT);

        let pending = sim.pending_feedback().to_vec();
        let drained = sim.drain_feedback();

        assert_eq!(pending, [Feedback::Fired]);
        assert_eq!(drained, pending);
        assert!(sim.pending_feedback().is_empty());
    }

    use crate::test_support::world_with;

    /// Ticks that settle any lean: twice the blend time.
    const SETTLE_TICKS: usize = 30;

    fn leaning(side: Option<LeanSide>) -> SearchlightCommand {
        SearchlightCommand {
            lean: side,
            ..SearchlightCommand::default()
        }
    }

    fn walking(side: Option<LeanSide>) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            lean: side,
            ..SearchlightCommand::default()
        }
    }

    fn hold(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(command, DT);
        }
    }

    fn standing_eye(sim: &SearchlightSim) -> Vec3 {
        let player = sim.player();
        player.eye_position()
    }

    fn open_sim() -> SearchlightSim {
        arena_sim(rifle_with(5), vec![])
    }

    #[test]
    fn max_speed_is_the_unleaned_walking_speed_even_while_leaning() {
        let config = test_config(rifle_with(5), vec![]);
        let walking_speed = config.move_settings.max_speed;
        let mut sim = open_sim();

        let at_rest = sim.max_speed();
        hold(&mut sim, &walking(Some(LeanSide::Left)), SETTLE_TICKS);
        let leaning = sim.max_speed();

        assert_eq!(walking_speed, 4.0, "the test tuning walks at 4 m/s");
        assert_eq!(at_rest, walking_speed);
        assert_eq!(leaning, walking_speed);
    }

    #[test]
    fn holding_lean_left_settles_the_eye_0_35_m_left() {
        let mut sim = open_sim();

        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(0.35, 0.0, 0.0)) < 1e-3,
            "left is +X at yaw 0: {offset:?}"
        );
        assert!((sim.player_lean().amount() + 1.0).abs() < 1e-4);
        let roll = sim.player_lean().roll(sim.lean_tuning());
        assert!(
            (roll + 12.0_f32.to_radians()).abs() < 1e-4,
            "rolled toward the left: {roll}"
        );
    }

    #[test]
    fn holding_lean_right_settles_the_eye_0_35_m_right() {
        let mut sim = open_sim();

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(-0.35, 0.0, 0.0)) < 1e-3,
            "right is -X at yaw 0: {offset:?}"
        );
        assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
        let roll = sim.player_lean().roll(sim.lean_tuning());
        assert!(
            (roll - 12.0_f32.to_radians()).abs() < 1e-4,
            "rolled toward the right: {roll}"
        );
    }

    #[test]
    fn a_lean_follows_the_players_facing() {
        let mut sim = open_sim();
        let turn_left = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: FRAC_PI_2,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn_left, DT);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(0.0, 0.0, 0.35)) < 1e-3,
            "facing +X, right is +Z: {offset:?}"
        );
    }

    #[test]
    fn releasing_the_lean_returns_the_eye_to_standing() {
        let mut sim = open_sim();
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount() + 1.0).abs() < 1e-4,
            "the lean never settled"
        );

        hold(&mut sim, &leaning(None), SETTLE_TICKS);

        assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
        assert_eq!(sim.player_lean().amount(), 0.0);
        assert_eq!(sim.player_lean().roll(sim.lean_tuning()), 0.0);
    }

    #[test]
    fn the_first_lean_tick_moves_the_eye_less_than_a_full_lean() {
        let mut sim = open_sim();

        sim.tick(&leaning(Some(LeanSide::Left)), DT);

        let sideways = sim.player_eye().x - standing_eye(&sim).x;
        assert!(sideways > 0.0, "the eye did not move left: {sideways}");
        assert!(sideways < 0.35 - 0.05, "the lean snapped: {sideways}");
        let amount = sim.player_lean().amount();
        assert!(amount < 0.0 && amount > -1.0, "{amount}");
    }

    #[test]
    fn a_wall_0_15_m_beside_the_capsule_stops_the_lean_short_of_it() {
        const FACE: f32 = 0.45;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let along_x = |near: f32, far: f32| (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0));
        let along_z = |near: f32, far: f32| (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far));
        // Facing +X (yaw a quarter turn) the player's right is +Z and its left is -Z.
        let cases = [
            (LeanSide::Left, 0.0, along_x(FACE, FACE + 1.0)),
            (LeanSide::Right, 0.0, along_x(-FACE - 1.0, -FACE)),
            (LeanSide::Left, FRAC_PI_2, along_z(-FACE - 1.0, -FACE)),
            (LeanSide::Right, FRAC_PI_2, along_z(FACE, FACE + 1.0)),
        ];
        for (side, yaw, wall) in cases {
            let mut sim = SearchlightSim::new(
                world_with(&[floor, wall]),
                Vec3::ZERO,
                &[],
                test_config(rifle_with(5), vec![]),
            );
            let turn = SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: yaw,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            };
            sim.tick(&turn, DT);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let out = sim.player_eye() - standing_eye(&sim);
            let sideways = out.length();
            assert!(
                sideways <= FACE - 0.15 + 1e-3,
                "{side:?} at yaw {yaw}: the eye is {sideways} m out, within 0.15 m of the wall at {FACE}"
            );
            let amount = sim.player_lean().amount().abs();
            assert!(
                amount < 1.0,
                "{side:?} at yaw {yaw}: a full lean against a wall"
            );
            assert!(
                (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
                "{side:?} at yaw {yaw}: the lean should use all the room, got {amount}"
            );
        }
    }

    /// The 5 cm wall of the thin-cover tests: its near face is `THIN_FACE` m from the player's
    /// centre line, so a full lean's eye (0.35 m out) clears it but the arm (about 0.7 m out)
    /// reaches through it.
    const THIN_FACE: f32 = 0.5;
    const THIN_WALL: f32 = 0.05;

    /// A sim on a floor with a 5 cm wall beside the player on `side` when the player faces
    /// `yaw`, the player having turned to face that way.
    fn sim_beside_thin_wall(side: LeanSide, yaw: f32) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let (near, far) = (THIN_FACE, THIN_FACE + THIN_WALL);
        // Facing +X (a quarter turn) the player's right is +Z and its left is -Z.
        let wall = match (side, yaw == 0.0) {
            (LeanSide::Left, true) => (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0)),
            (LeanSide::Right, true) => (Vec3::new(-far, 0.0, -5.0), Vec3::new(-near, 4.0, 5.0)),
            (LeanSide::Left, false) => (Vec3::new(-5.0, 0.0, -far), Vec3::new(5.0, 4.0, -near)),
            (LeanSide::Right, false) => (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far)),
        };
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        sim
    }

    /// The world direction of `side` for a player facing `yaw`.
    fn side_direction(side: LeanSide, yaw: f32) -> Vec3 {
        let left = Quat::from_rotation_y(yaw) * Vec3::X;
        match side {
            LeanSide::Left => left,
            LeanSide::Right => -left,
        }
    }

    #[test]
    fn a_full_lean_toward_a_5_cm_wall_keeps_every_part_short_of_its_near_face() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Left, LeanSide::Right] {
                let mut sim = sim_beside_thin_wall(side, yaw);

                hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

                let state = sim.player();
                let (position, facing) = (state.position, Quat::from_rotation_y(state.yaw));
                let toward = side_direction(side, yaw);
                for volume in sim.player_hit_volumes() {
                    for corner in volume_corners(volume) {
                        let out = (facing * corner).dot(toward) + position.dot(toward);
                        assert!(
                            out <= THIN_FACE + 1e-3,
                            "{side:?} at yaw {yaw}: a corner of {:?} is {out} m out, past the \
                             wall's near face at {THIN_FACE}",
                            volume.tag
                        );
                    }
                }
                let amount = sim.player_lean().amount().abs();
                assert!(
                    amount > 0.1 && amount < 1.0,
                    "{side:?} at yaw {yaw}: the lean should be shortened, not gone or full: {amount}"
                );
            }
        }
    }

    /// The eight corners of `volume` in the body frame.
    fn volume_corners(volume: &HitVolume) -> Vec<Vec3> {
        let half = volume.half_extents;
        [-1.0, 1.0]
            .into_iter()
            .flat_map(|sx| {
                [-1.0, 1.0].into_iter().flat_map(move |sy| {
                    [-1.0, 1.0]
                        .into_iter()
                        .map(move |sz| Vec3::new(sx * half.x, sy * half.y, sz * half.z))
                })
            })
            .map(|local| volume.offset + volume.rotation * local)
            .collect()
    }

    #[test]
    fn a_shot_from_behind_a_5_cm_wall_at_the_leaned_arm_strikes_the_wall() {
        for side in [LeanSide::Left, LeanSide::Right] {
            let mut sim = sim_beside_thin_wall(side, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let aim = sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            let toward = side_direction(side, 0.0);

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the wall or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot at the leaned arm from behind the wall"
            );
        }
    }

    /// The volume for `part` among `volumes` in any order.
    fn volume_of_slice(volumes: &[HitVolume], part: BodyPart) -> HitVolume {
        *volumes
            .iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
    }

    #[test]
    fn stepping_away_from_a_thin_wall_lets_the_lean_grow_back_to_full() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let held_short = sim.player_lean().amount();
        let away = SearchlightCommand {
            movement: CharacterCommand {
                right: -1.0,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        hold(&mut sim, &away, 90);

        assert!(
            held_short > 0.1 && held_short < 0.9,
            "the thin wall should hold the lean short first: {held_short}"
        );
        assert!(
            sim.player().position.x > 1.0,
            "the player never stepped away: {:?}",
            sim.player().position
        );
        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the lean should grow back to full: {}",
            sim.player_lean().amount()
        );
    }

    use std::f32::consts::FRAC_PI_4;

    /// A sim on a floor with `wall` beside the player, who has turned `yaw` radians.
    fn sim_with_wall(wall: (Vec3, Vec3), yaw: f32) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        sim
    }

    /// Every corner of every leaned volume of `sim`'s player, in the world.
    fn leaned_corners(sim: &SearchlightSim) -> Vec<Vec3> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        sim.player_hit_volumes()
            .iter()
            .flat_map(volume_corners)
            .map(|corner| state.position + facing * corner)
            .collect()
    }

    #[test]
    fn a_diagonal_lean_toward_a_thin_wall_keeps_every_part_on_this_side_of_its_near_face() {
        // Facing a diagonal the player's right is (-1, 0, 1) / sqrt 2. The wall's near face is
        // the plane x = -0.424, 0.6 m out along that line and clear of the 0.405 m hull; the
        // wall is 5 cm thick across x.
        const NEAR_X: f32 = -0.424;
        let wall = (
            Vec3::new(NEAR_X - THIN_WALL, 0.0, -5.0),
            Vec3::new(NEAR_X, 4.0, 5.0),
        );
        let mut sim = sim_with_wall(wall, FRAC_PI_4);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        for corner in leaned_corners(&sim) {
            assert!(
                corner.x >= NEAR_X - 1e-3,
                "a corner at {corner:?} is past the near face at x = {NEAR_X}"
            );
        }
        let amount = sim.player_lean().amount();
        assert!(amount > 0.1 && amount < 1.0, "{amount}");
    }

    #[test]
    fn a_lean_toward_a_5_cm_wall_the_arm_would_end_inside_stops_short_of_its_near_face() {
        // The arm's upper outer corners travel 0.706 m on a full lean, so they would end inside
        // this wall, whose far face is 0.73 m out.
        const NEAR: f32 = 0.68;
        for side in [LeanSide::Left, LeanSide::Right] {
            let wall = match side {
                LeanSide::Left => (Vec3::new(NEAR, 0.0, -5.0), Vec3::new(NEAR + 0.05, 4.0, 5.0)),
                LeanSide::Right => (
                    Vec3::new(-NEAR - 0.05, 0.0, -5.0),
                    Vec3::new(-NEAR, 4.0, 5.0),
                ),
            };
            let mut sim = sim_with_wall(wall, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let toward = side_direction(side, 0.0);
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
                );
            }
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_post_stops_short_and_a_shot_from_behind_hits_the_post() {
        // The post is narrower in depth than the gap between the arm's corner rays (z = +-0.1),
        // so rays at the corners alone miss it.
        const NEAR: f32 = 0.52;
        for side in [LeanSide::Left, LeanSide::Right] {
            let post = match side {
                LeanSide::Left => (
                    Vec3::new(NEAR, 0.0, -0.025),
                    Vec3::new(NEAR + 0.05, 4.0, 0.025),
                ),
                LeanSide::Right => (
                    Vec3::new(-NEAR - 0.05, 0.0, -0.025),
                    Vec3::new(-NEAR, 4.0, 0.025),
                ),
            };
            let mut sim = sim_with_wall(post, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let toward = side_direction(side, 0.0);
            let mut aim =
                sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            aim.z = sim.player().position.z;

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the post or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot from behind the post at the leaned arm"
            );
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the post's near face"
                );
            }
        }
    }

    /// The box from `near` to `near + depth` out toward `side`, spanning `ys` and `zs`.
    fn box_toward(
        side: LeanSide,
        near: f32,
        depth: f32,
        ys: (f32, f32),
        zs: (f32, f32),
    ) -> (Vec3, Vec3) {
        match side {
            LeanSide::Left => (
                Vec3::new(near, ys.0, zs.0),
                Vec3::new(near + depth, ys.1, zs.1),
            ),
            LeanSide::Right => (
                Vec3::new(-near - depth, ys.0, zs.0),
                Vec3::new(-near, ys.1, zs.1),
            ),
        }
    }

    #[test]
    fn a_lean_toward_a_20_cm_wall_stops_short_of_its_near_face() {
        // Thinner than THIN_WALL_MAX, so the arm ending inside it must read it as thin.
        const NEAR: f32 = 0.5;
        for side in [LeanSide::Left, LeanSide::Right] {
            let wall = box_toward(side, NEAR, 0.2, (0.0, 4.0), (-5.0, 5.0));
            let mut sim = sim_with_wall(wall, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let toward = side_direction(side, 0.0);
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
                );
            }
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_post_off_the_arms_centre_depth_stops_short_and_blocks_a_shot() {
        // The post sits between z = 0 and the arm's corners at z = 0.1, where only samples
        // spaced 4 cm or closer land on it.
        const NEAR: f32 = 0.52;
        const SHOT_Z: f32 = 0.07;
        for side in [LeanSide::Left, LeanSide::Right] {
            let post = box_toward(side, NEAR, 0.05, (0.0, 4.0), (0.045, 0.095));
            let mut sim = sim_with_wall(post, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let toward = side_direction(side, 0.0);
            let mut aim =
                sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            aim.z = sim.player().position.z + SHOT_Z;

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the post or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot from behind the post at the leaned arm"
            );
            let amount = sim.player_lean().amount().abs();
            assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_bar_between_sample_rows_stops_short() {
        // A bar 5 cm tall across the arm's height, off the arm's centre row, which only
        // samples spaced 4 cm or closer land on.
        const NEAR: f32 = 0.52;
        let bottom = STAND_HEIGHT + 0.08;
        for side in [LeanSide::Left, LeanSide::Right] {
            let bar = box_toward(side, NEAR, 0.05, (bottom, bottom + 0.05), (-5.0, 5.0));
            let mut sim = sim_with_wall(bar, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let amount = sim.player_lean().amount().abs();
            assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
        }
    }

    #[test]
    fn releasing_a_lean_while_strafing_into_a_thin_wall_keeps_every_part_short() {
        // The lean blends back from the side it is on, so that side is still checked once the
        // lean is released.
        const NEAR: f32 = 0.74;
        let wall = box_toward(LeanSide::Right, NEAR, 0.05, (0.0, 4.0), (-5.0, 5.0));
        let mut sim = sim_with_wall(wall, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let strafe = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            ..leaning(None)
        };
        let toward = side_direction(LeanSide::Right, 0.0);
        let mut deepest = f32::NEG_INFINITY;

        for _ in 0..SETTLE_TICKS {
            sim.tick(&strafe, DT);
            for corner in leaned_corners(&sim) {
                deepest = deepest.max(corner.dot(toward));
            }
        }

        assert!(
            deepest <= NEAR + 1e-3,
            "a corner reached {deepest} m out, past the near face at {NEAR}"
        );
    }

    #[test]
    fn a_low_wall_just_under_the_thin_limit_met_at_an_angle_keeps_the_arm_inside_it() {
        // 29.5 cm thick, below the eye, met turned 0.25 rad: along the turned lean ray it reads
        // over THIN_WALL_MAX, but square to its face it is thin.
        const NEAR: f32 = 0.41;
        const DEPTH: f32 = 0.295;
        let wall = box_toward(LeanSide::Right, NEAR, DEPTH, (0.0, 1.45), (-5.0, 5.0));
        let mut sim = sim_with_wall(wall, 0.25);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let far = -(NEAR + DEPTH);
        for corner in leaned_corners(&sim) {
            assert!(
                corner.x >= far + 1e-3,
                "a corner at {corner:?} is past the far face at x = {far}"
            );
        }
        let arm = sim.player().position
            + Quat::from_rotation_y(sim.player().yaw)
                * volume_of_slice(sim.player_hit_volumes(), BodyPart::RightArm).offset;
        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: Vec3::new(far - 1.0, arm.y, arm.z),
                direction: Vec3::X,
                range: 5.0,
                ignore: None,
            },
        )
        .expect("the shot meets the wall or the arm");
        assert_eq!(strike.tag, SurfaceTag::World, "a shot from behind the wall");
    }

    #[test]
    fn a_thin_wall_on_the_right_does_not_shorten_a_lean_to_the_left() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);

        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!((amount + 1.0).abs() < 1e-3, "{amount}");
    }

    #[test]
    fn a_thin_parapet_below_the_torso_does_not_shorten_the_lean() {
        let near = THIN_FACE;
        let parapet = (
            Vec3::new(-near - THIN_WALL, 0.0, -5.0),
            Vec3::new(-near, 0.7, 5.0),
        );
        // A fully right-leaned arm's lowest outer corner is 0.78 m up, so this clears it.
        let mut sim = sim_with_wall(parapet, 0.0);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!((amount - 1.0).abs() < 1e-3, "{amount}");
    }

    #[test]
    fn switching_the_lean_from_the_open_side_to_a_thin_wall_stops_short_of_the_wall() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount() + 1.0).abs() < 1e-3,
            "the lean away from the wall never settled"
        );

        hold(&mut sim, &leaning(Some(LeanSide::Right)), 2 * SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!(amount > 0.1 && amount < 1.0, "{amount}");
        for corner in leaned_corners(&sim) {
            assert!(
                -corner.x <= THIN_FACE + 1e-3,
                "a corner at {corner:?} is past the near face {THIN_FACE} m out"
            );
        }
    }

    #[test]
    fn walking_while_leaning_covers_less_ground_than_walking_upright() {
        let travelled = |side: Option<LeanSide>| {
            let mut sim = open_sim();
            hold(&mut sim, &walking(side), 60);
            sim.player().position.z
        };

        let upright = travelled(None);
        let leaning = travelled(Some(LeanSide::Left));

        assert!(upright > 1.0, "upright barely moved: {upright}");
        assert!(leaning > 0.5, "a lean should slow, not stop: {leaning}");
        assert!(
            leaning < upright * 0.75,
            "leaning {leaning} m vs upright {upright} m"
        );
    }

    /// A dummy on a 0.3 m plinth 8 m ahead whose torso, 0.4 m wide, spans both the upright
    /// eye's line (x = 0) and the line of an eye leaned fully right (x = -0.35) at eye
    /// height; with `corner`, a wall across the upright line that leaves the right-leaned
    /// line open.
    fn corner_sim(corner: bool) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
        let wall = (Vec3::new(-0.2, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
        let boxes: Vec<_> = [Some(floor), Some(plinth), corner.then_some(wall)]
            .into_iter()
            .flatten()
            .collect();
        SearchlightSim::new(
            world_with(&boxes),
            Vec3::ZERO,
            &[Vec3::new(-0.175, 0.3, 8.0)],
            test_config(rifle_with(5), vec![]),
        )
    }

    /// Fires while holding `side` and ticks until the round has landed or ended; returns the
    /// feedback of the shot.
    fn fire_while(sim: &mut SearchlightSim, side: Option<LeanSide>) -> Vec<Feedback> {
        hold(sim, &leaning(side), SETTLE_TICKS);
        let shot = SearchlightCommand {
            fire: true,
            lean: side,
            ..SearchlightCommand::default()
        };
        run_until_settled(sim, &shot)
    }

    fn hit(feedback: &[Feedback]) -> bool {
        feedback
            .iter()
            .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
    }

    #[test]
    fn without_the_corner_the_same_upright_shot_hits_the_dummy() {
        let mut upright = corner_sim(false);

        let feedback = fire_while(&mut upright, None);

        assert!(hit(&feedback), "the dummy should stand in the open line");
        assert!(upright.dummy_body(0).expect("a dummy").health() < 100);
    }

    #[test]
    fn a_leaned_shot_hits_a_dummy_visible_only_past_the_corner() {
        let mut upright = corner_sim(true);
        let mut leaned = corner_sim(true);

        let upright_feedback = fire_while(&mut upright, None);
        let leaned_feedback = fire_while(&mut leaned, Some(LeanSide::Right));

        assert!(
            !hit(&upright_feedback),
            "the corner should cover the upright eye"
        );
        assert_eq!(upright.dummy_body(0).expect("a dummy").health(), 100);
        assert!(hit(&leaned_feedback), "the leaned eye sees past the corner");
        assert!(leaned.dummy_body(0).expect("a dummy").health() < 100);
    }

    #[test]
    fn restart_stands_the_player_upright() {
        let mut sim = open_sim();
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            sim.player_lean().amount() < -0.99,
            "the lean never settled before the restart"
        );
        sim.kill_player();

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(sim.player_lean().amount(), 0.0);
        assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
    }

    #[test]
    fn sidestepping_into_a_wall_while_leaned_pulls_the_lean_in() {
        const FACE: f32 = -1.5;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let wall = (Vec3::new(FACE - 1.0, 0.0, -5.0), Vec3::new(FACE, 4.0, 5.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
        let sidestep = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        for tick in 0..400 {
            sim.tick(&sidestep, DT);

            let gap = sim.player_eye().x - FACE;
            assert!(
                gap >= 0.15 - 1e-3,
                "tick {tick}: the eye is {gap} m from the wall"
            );
        }

        assert!(
            sim.player().position.x < -0.8,
            "the player never reached the wall: {:?}",
            sim.player().position
        );
        assert!(
            sim.player_lean().amount() < 1.0,
            "still a full lean against the wall"
        );
    }

    #[test]
    fn a_shot_on_the_first_lean_tick_leaves_from_the_part_leaned_eye() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
        // Its edge at x = -0.01 blocks the upright line (x = 0) but not an eye already 0.023 m
        // to the right, which is where the first lean tick puts it.
        let wall = (Vec3::new(-0.01, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, plinth, wall]),
            Vec3::ZERO,
            &[Vec3::new(-0.175, 0.3, 8.0)],
            test_config(rifle_with(5), vec![]),
        );
        let shot = SearchlightCommand {
            fire: true,
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        sim.tick(&shot, DT);

        let sideways = standing_eye(&sim).x - sim.player_eye().x;
        assert!(
            sideways > 0.01 + 1e-3 && sideways < 0.05,
            "the first tick should lean a little: {sideways}"
        );
        let mut feedback = sim.drain_feedback();
        feedback.extend(run_until_settled(&mut sim, &idle()));
        assert!(
            hit(&feedback),
            "the shot should leave from the eye as leaned that tick"
        );
    }

    /// Where the player's `part` centre stands upright, in the body frame around the capsule
    /// centre.
    fn upright_centre(part: BodyPart) -> Vec3 {
        player_hit_volumes()
            .into_iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
            .offset
    }

    /// Where the player's `part` centre sits when fully leaning `side`, in the body frame
    /// (right is -X): head, torso and arms roll 12 degrees about the hips (0.10 m below the
    /// capsule centre) and slide so the head centre is 0.35 m toward `side`; the legs stay.
    fn leaned_centre(part: BodyPart, side: LeanSide) -> Vec3 {
        let sign = match side {
            LeanSide::Right => 1.0,
            LeanSide::Left => -1.0,
        };
        let hip = Vec3::new(0.0, -0.10, 0.0);
        let roll = Quat::from_rotation_z(sign * 12.0_f32.to_radians());
        let rolled = |point: Vec3| hip + roll * (point - hip);
        if matches!(part, BodyPart::LeftLeg | BodyPart::RightLeg) {
            return upright_centre(part);
        }
        let slide = -sign * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
        rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
    }

    /// What a ray cast from 3 m in front of the player at the body-frame point `centre`, straight
    /// at it, strikes first.
    fn struck_at(sim: &SearchlightSim, centre: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let aim = state.position + facing * centre;
        let forward = facing * Vec3::Z;
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: aim + forward * 3.0,
                direction: -forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    /// A sim on open ground whose player has turned `yaw` radians and settled a full lean to
    /// `side`.
    fn leaned_player(yaw: f32, side: LeanSide) -> SearchlightSim {
        let mut sim = open_sim();
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount().abs() - 1.0).abs() < 1e-4,
            "the lean never settled"
        );
        sim
    }

    #[test]
    fn a_ray_at_the_leaned_part_hits_it() {
        let cases = [
            (LeanSide::Left, BodyPart::Head),
            (LeanSide::Left, BodyPart::LeftArm),
            (LeanSide::Right, BodyPart::Head),
            (LeanSide::Right, BodyPart::RightArm),
        ];
        for yaw in [0.0, FRAC_PI_2] {
            for (side, part) in cases {
                let sim = leaned_player(yaw, side);

                let struck = struck_at(&sim, leaned_centre(part, side));

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(part)),
                    "leaning {side:?} at yaw {yaw}: a ray at the {part:?}"
                );
            }
        }
    }

    #[test]
    fn legs_stay_at_the_standing_position_while_leaning() {
        for yaw in [0.0, FRAC_PI_2] {
            let sim = leaned_player(yaw, LeanSide::Right);

            let head = struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right));
            // 0.05 m below the torso's bottom: legs that rolled with the upper body would be
            // about 0.17 m off here.
            let legs = [0.12, -0.12].map(|x| struck_at(&sim, Vec3::new(x, -0.15, 0.0)));

            assert_eq!(
                head,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "yaw {yaw}: the head did not follow the lean"
            );
            assert_eq!(
                legs,
                [
                    Some(SurfaceTag::Player(BodyPart::LeftLeg)),
                    Some(SurfaceTag::Player(BodyPart::RightLeg)),
                ],
                "yaw {yaw}: rays at the tops of the standing legs"
            );
        }
    }

    /// Ticks `sim` for `ticks` ticks holding `side` with god mode on, and returns all feedback.
    fn run_leaning(
        sim: &mut SearchlightSim,
        side: Option<LeanSide>,
        ticks: usize,
    ) -> Vec<Feedback> {
        let command = SearchlightCommand {
            lean: side,
            god_mode: true,
            ..SearchlightCommand::default()
        };
        let mut feedback = Vec::new();
        for _ in 0..ticks {
            sim.tick(&command, DT);
            feedback.extend(sim.drain_feedback());
        }
        feedback
    }

    /// The player at the origin facing +Z behind a 3 m wall across z in [0.6, 0.9] whose corner
    /// edge is at x = -0.44 (the wall runs off toward +X), the lean already settled toward
    /// `side`, and then an enemy 8 m ahead and 3 m to the right, facing the player and
    /// aiming at `aim_at`. Seen from the enemy, a point on the player's line of x -0.35 or
    /// further right clears the corner and one at x -0.12 or further left is behind the wall.
    fn corner_duel(side: Option<LeanSide>, aim_at: BodyPart) -> SearchlightSim {
        let mut sim = corner_scene(aim_at);
        hold(&mut sim, &leaning(side), SETTLE_TICKS);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        sim
    }

    /// [`corner_duel`]'s scene before the player moves and with the enemy not yet spawned.
    fn corner_scene(aim_at: BodyPart) -> SearchlightSim {
        let wall = (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 3.0, 0.9));
        let enemy = Vec3::new(-3.0, 0.0, 8.0);
        let toward_player = enemy + Vec3::new(0.1, 0.0, -0.28);
        let arena = arena_with(&[wall], Vec3::ZERO, &[enemy], &[toward_player]);
        let mut config = test_config(rifle_with(30), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.patrol_speed = 0.0;
        config.enemy_aim_at = aim_at;
        SearchlightSim::with_start(arena, config, Start::Empty)
    }

    fn enemy_fired_count(feedback: &[Feedback]) -> usize {
        feedback
            .iter()
            .filter(|fb| matches!(fb, Feedback::EnemyFired { .. }))
            .count()
    }

    fn parts_hit(feedback: &[Feedback]) -> Vec<BodyPart> {
        feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::PlayerHit { part, .. } => Some(*part),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_upright_player_behind_a_corner_is_unseen() {
        let mut sim = corner_scene(BodyPart::Torso);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        hold(&mut sim, &leaning(None), SETTLE_TICKS);
        assert_eq!(sim.player_lean().amount(), 0.0, "the lean never released");
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_leaning(&mut sim, None, 60);

        assert_eq!(enemy_fired_count(&feedback), 0, "{feedback:?}");
        assert!(parts_hit(&feedback).is_empty(), "{feedback:?}");
    }

    #[test]
    fn leaning_past_the_corner_is_seen() {
        let mut sim = corner_duel(Some(LeanSide::Right), BodyPart::LeftLeg);

        let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 60);

        assert!(
            enemy_fired_count(&feedback) >= 1,
            "the enemy never saw the player lean out: {feedback:?}"
        );
    }

    #[test]
    fn enemy_shots_at_hidden_parts_strike_the_wall() {
        // `None`: the shot is fired but strikes the wall, never the player.
        let cases = [
            (BodyPart::Head, Some(BodyPart::Head)),
            (BodyPart::RightArm, Some(BodyPart::RightArm)),
            (BodyPart::LeftLeg, None),
            (BodyPart::RightLeg, None),
            (BodyPart::LeftArm, None),
        ];
        for (aim_at, outcome) in cases {
            let mut sim = corner_duel(Some(LeanSide::Right), aim_at);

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
                    "{aim_at:?}: a shot reached the player past the wall: {hits:?}"
                ),
            }
        }
    }

    /// `(min, max)` of the box `turn` carries the box `(min, max)` to; `turn` is a quarter or
    /// half turn about +Y, so the result stays axis aligned.
    fn turned_box(turn: Quat, (min, max): (Vec3, Vec3)) -> (Vec3, Vec3) {
        let a = turn * min;
        let b = turn * max;
        (a.min(b), a.max(b))
    }

    /// [`corner_scene`] turned `yaw` radians about the player, who is turned to face along the
    /// turned scene's +Z. The enemy is not spawned.
    fn turned_corner_scene(yaw: f32, aim_at: BodyPart) -> SearchlightSim {
        let turn = Quat::from_rotation_y(yaw);
        let wall = turned_box(turn, (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 3.0, 0.9)));
        let enemy = turn * Vec3::new(-3.0, 0.0, 8.0);
        let toward_player = turn * Vec3::new(-2.9, 0.0, 7.72);
        let arena = arena_with(&[wall], Vec3::ZERO, &[enemy], &[toward_player]);
        let mut config = test_config(rifle_with(30), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.patrol_speed = 0.0;
        config.enemy_aim_at = aim_at;
        let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
        let face = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&face, DT);
        let facing = Quat::from_rotation_y(sim.player().yaw) * Vec3::Z;
        assert!(
            facing.distance(turn * Vec3::Z) < 1e-3,
            "the player faces {facing:?}, not {:?}",
            turn * Vec3::Z
        );
        sim
    }

    const TURNS: [f32; 2] = [FRAC_PI_2, std::f32::consts::PI];

    #[test]
    fn an_upright_player_behind_a_turned_corner_is_unseen() {
        for yaw in TURNS {
            let mut sim = turned_corner_scene(yaw, BodyPart::Torso);
            hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
            hold(&mut sim, &leaning(None), SETTLE_TICKS);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");

            let feedback = run_leaning(&mut sim, None, 60);

            assert_eq!(enemy_fired_count(&feedback), 0, "yaw {yaw}: {feedback:?}");
            assert!(parts_hit(&feedback).is_empty(), "yaw {yaw}: {feedback:?}");
        }
    }

    #[test]
    fn leaning_past_a_turned_corner_is_seen() {
        for yaw in TURNS {
            let mut sim = turned_corner_scene(yaw, BodyPart::LeftLeg);
            hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");

            let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 60);

            assert!(
                enemy_fired_count(&feedback) >= 1,
                "yaw {yaw}: the enemy never saw the player lean out: {feedback:?}"
            );
        }
    }

    #[test]
    fn enemy_shots_past_a_turned_corner_hit_only_the_exposed_part() {
        let cases = [
            (BodyPart::Head, Some(BodyPart::Head)),
            (BodyPart::LeftArm, None),
        ];
        for yaw in TURNS {
            for (aim_at, outcome) in cases {
                let mut sim = turned_corner_scene(yaw, aim_at);
                hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
                sim.spawn_enemy(0, Grade::Experienced)
                    .expect("the marker is free");

                let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 30);

                assert!(
                    enemy_fired_count(&feedback) >= 1,
                    "yaw {yaw}, {aim_at:?}: the enemy never fired: {feedback:?}"
                );
                let hits = parts_hit(&feedback);
                match outcome {
                    Some(part) => assert!(
                        !hits.is_empty() && hits.iter().all(|&struck| struck == part),
                        "yaw {yaw}, {aim_at:?}: struck {hits:?}, expected only {part:?}"
                    ),
                    None => assert!(
                        hits.is_empty(),
                        "yaw {yaw}, {aim_at:?}: a shot reached the player: {hits:?}"
                    ),
                }
            }
        }
    }

    #[test]
    fn the_line_an_enemy_fires_on_strikes_the_exposed_part_or_the_wall() {
        let wall = SurfaceTag::World;
        let cases = [
            (BodyPart::Head, SurfaceTag::Player(BodyPart::Head)),
            (BodyPart::RightArm, SurfaceTag::Player(BodyPart::RightArm)),
            (BodyPart::LeftLeg, wall),
            (BodyPart::RightLeg, wall),
            (BodyPart::LeftArm, wall),
        ];
        for yaw in [0.0, FRAC_PI_2, std::f32::consts::PI] {
            for (aim_at, expected) in cases {
                let mut sim = turned_corner_scene(yaw, aim_at);
                hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
                sim.spawn_enemy(0, Grade::Experienced)
                    .expect("the marker is free");
                let handle = sim.targets[sim.dummy_count]
                    .handle
                    .expect("the enemy spawned");
                let eye = sim.enemy_state(0).expect("alive").eye_position();

                let strike = resolve_shot(
                    &sim.world,
                    ShotRay {
                        origin: eye,
                        direction: sim.player_aim_point() - eye,
                        range: 30.0,
                        ignore: Some(handle),
                    },
                );

                assert_eq!(
                    strike.map(|strike| strike.tag),
                    Some(expected),
                    "yaw {yaw}, aiming at {aim_at:?}"
                );
            }
        }
    }

    #[test]
    fn restarting_while_leaning_stands_the_hit_volumes_upright() {
        let mut sim = leaned_player(0.0, LeanSide::Right);
        sim.kill_player();

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(sim.player_lean().amount(), 0.0);
        assert_eq!(
            struck_at(&sim, upright_centre(BodyPart::Head)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a ray at the upright head"
        );
        assert_eq!(
            struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right)),
            None,
            "a ray where the leaned head was"
        );
    }

    /// Where the player's `part` centre sits leaning `amount` of a full lean to the right
    /// (negative leans left), in the body frame.
    fn leaned_centre_by(part: BodyPart, amount: f32) -> Vec3 {
        let hip = Vec3::new(0.0, -0.10, 0.0);
        let roll = Quat::from_rotation_z(amount * 12.0_f32.to_radians());
        let rolled = |point: Vec3| hip + roll * (point - hip);
        let slide = -amount * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
        rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
    }

    #[test]
    fn a_partial_lean_holds_the_hit_volumes_at_that_amount() {
        const FACE: f32 = 0.45;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let wall = (
            Vec3::new(-FACE - 1.0, 0.0, -5.0),
            Vec3::new(-FACE, 4.0, 5.0),
        );
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let amount = sim.player_lean().amount();
        assert!(
            (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
            "the wall should hold the lean part way, got {amount}"
        );

        let partial = struck_at(&sim, leaned_centre_by(BodyPart::Head, amount));
        let mut full = leaned_centre_by(BodyPart::Head, 1.0);
        // Inside the head of a full lean, 0.02 m clear of the head of this one.
        full.x -= 0.09;
        let beyond = struck_at(&sim, full);

        assert_eq!(partial, Some(SurfaceTag::Player(BodyPart::Head)));
        assert_ne!(beyond, Some(SurfaceTag::Player(BodyPart::Head)));
    }

    #[test]
    fn a_ray_at_the_head_as_leaned_last_tick_hits_it_throughout_the_blend() {
        let mut sim = open_sim();
        let mut previous = sim.player_lean().amount();

        for tick in 0..SETTLE_TICKS {
            sim.tick(&leaning(Some(LeanSide::Right)), DT);

            let struck = struck_at(&sim, leaned_centre_by(BodyPart::Head, previous));
            assert_eq!(
                struck,
                Some(SurfaceTag::Player(BodyPart::Head)),
                "tick {tick}: a ray at the head as leaned {previous} after the tick before"
            );
            previous = sim.player_lean().amount();
        }
    }

    /// The player's volume for `part` among six in [`BodyPart::ALL`] order or any other.
    fn volume_of(volumes: &[HitVolume; 6], part: BodyPart) -> HitVolume {
        *volumes
            .iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
    }

    /// The player's six volumes leaning `amount` of a full lean (right positive), in the body
    /// frame.
    fn volumes_leaning(amount: f32, tuning: &LeanTuning) -> [HitVolume; 6] {
        let side = if amount < 0.0 {
            LeanSide::Left
        } else {
            LeanSide::Right
        };
        let lean = Lean::default().step(
            Some(side),
            LeanReach::FULL,
            amount.abs() * tuning.blend_seconds,
            tuning,
        );
        lean_volumes(&player_hit_volumes(), lean, tuning)
    }

    /// The body-frame heights of the hip band the lean opens in `volumes`: from the lower of the
    /// legs' tops and the torso's lowest bottom corner, up to the highest point of the torso's
    /// and arms' bottom edges.
    fn hip_band(volumes: &[HitVolume; 6]) -> (f32, f32) {
        let bottom_corners = |part| {
            let v = volume_of(volumes, part);
            [-1.0, 1.0].into_iter().flat_map(move |sx| {
                [-1.0, 1.0].into_iter().map(move |sz| {
                    let local = Vec3::new(
                        sx * v.half_extents.x,
                        -v.half_extents.y,
                        sz * v.half_extents.z,
                    );
                    (v.offset + v.rotation * local).y
                })
            })
        };
        let leg_top = |part| {
            let v = volume_of(volumes, part);
            v.offset.y + v.half_extents.y
        };
        let torso = bottom_corners(BodyPart::Torso);
        let arms = bottom_corners(BodyPart::LeftArm).chain(bottom_corners(BodyPart::RightArm));
        let lowest_torso = bottom_corners(BodyPart::Torso).fold(f32::INFINITY, f32::min);
        let low = leg_top(BodyPart::LeftLeg)
            .min(leg_top(BodyPart::RightLeg))
            .min(lowest_torso);
        let high = torso.chain(arms).fold(f32::NEG_INFINITY, f32::max);
        (low, high)
    }

    /// A sim on open ground whose player has turned `yaw` radians and is leaning `side` about
    /// halfway, with the amount a tick before the last (its hit volumes stand a step further
    /// on, which moves the hip band by millimetres).
    fn half_leaned_player(yaw: f32, side: LeanSide) -> (SearchlightSim, f32) {
        let mut sim = open_sim();
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        let mut previous = sim.player_lean().amount();
        for _ in 0..SETTLE_TICKS {
            sim.tick(&leaning(Some(side)), DT);
            let now = sim.player_lean().amount();
            if now.abs() >= 0.5 {
                assert!(previous.abs() > 0.4, "not about half: {previous}");
                return (sim, previous);
            }
            previous = now;
        }
        panic!("the lean never reached half");
    }

    /// Ray targets at the centre line of the leg on the side away from a lean to `side`, 5 cm
    /// above the leg tops, in the body frame.
    fn far_hip(side: LeanSide) -> Vec3 {
        let x = match side {
            LeanSide::Right => 0.12,
            LeanSide::Left => -0.12,
        };
        Vec3::new(x, -0.05, 0.0)
    }

    #[test]
    fn a_shot_at_the_far_hip_of_a_leaning_player_hits_the_torso() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                let sim = leaned_player(yaw, side);

                let struck = struck_at(&sim, far_hip(side));

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(BodyPart::Torso)),
                    "leaning {side:?} at yaw {yaw}: a shot at the far hip"
                );
            }
        }
    }

    #[test]
    fn level_shots_across_a_leaning_players_hips_all_hit_a_part() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                for full in [false, true] {
                    let (sim, amount) = if full {
                        let sim = leaned_player(yaw, side);
                        let amount = sim.player_lean().amount();
                        (sim, amount)
                    } else {
                        half_leaned_player(yaw, side)
                    };
                    let (_, top) = hip_band(&volumes_leaning(amount, sim.lean_tuning()));
                    let legs_top = -0.10;
                    let mut misses = Vec::new();

                    for column in 0..44 {
                        let x = -0.215 + 0.01 * column as f32;
                        let mut y = legs_top + 0.005;
                        while y < top - 0.005 {
                            let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                            if !matches!(struck, Some(SurfaceTag::Player(_))) {
                                misses.push((x, y, struck));
                            }
                            y += 0.01;
                        }
                    }

                    assert!(
                        misses.is_empty(),
                        "yaw {yaw}, {side:?}, full {full}, amount {amount}: {} shots passed \
                         through, first {:?}",
                        misses.len(),
                        misses.first()
                    );
                }
            }
        }
    }

    #[test]
    fn an_upright_player_has_exactly_the_six_part_volumes() {
        // The notch beside each hip, between the torso's side and the leg's outer edge below
        // the arm: only a hip piece present while upright would fill it.
        let notches = [0.21, -0.21].map(|x| Vec3::new(x, -0.075, 0.0));
        for yaw in [0.0, FRAC_PI_2] {
            let mut sim = open_sim();
            sim.tick(
                &SearchlightCommand {
                    movement: CharacterCommand {
                        yaw_delta: yaw,
                        ..CharacterCommand::default()
                    },
                    ..SearchlightCommand::default()
                },
                DT,
            );

            let at_parts = BodyPart::ALL.map(|part| struck_at(&sim, upright_centre(part)));
            let at_notches = notches.map(|notch| struck_at(&sim, notch));

            assert_eq!(
                at_parts,
                BodyPart::ALL.map(|part| Some(SurfaceTag::Player(part))),
                "yaw {yaw}: a shot at the centre of each part"
            );
            assert_eq!(
                at_notches,
                [None, None],
                "yaw {yaw}: the notches beside the hips"
            );
        }
    }

    #[test]
    fn releasing_the_lean_leaves_the_six_upright_volumes() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let mut sim = leaned_player(0.0, side);
            let while_leaning = struck_at(&sim, far_hip(side));

            hold(&mut sim, &leaning(None), SETTLE_TICKS);

            assert_eq!(sim.player_lean().amount(), 0.0, "the lean never released");
            assert_eq!(
                while_leaning,
                Some(SurfaceTag::Player(BodyPart::Torso)),
                "{side:?}: the hip piece was there while leaning"
            );
            let notch = struck_at(&sim, Vec3::new(far_hip(side).x * 1.75, -0.075, 0.0));
            assert_eq!(
                notch, None,
                "{side:?}: the notch beside the hip once upright"
            );
        }
    }

    #[test]
    fn a_shot_at_a_leaning_players_leg_top_still_hits_the_leg() {
        // 1 cm under the leg tops, where the piece reaches down beside the legs but a shot from
        // the front meets the leg first.
        let legs = [(0.12, BodyPart::LeftLeg), (-0.12, BodyPart::RightLeg)];
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Right, LeanSide::Left] {
                let sim = leaned_player(yaw, side);

                for (x, leg) in legs {
                    let struck = struck_at(&sim, Vec3::new(x, -0.11, 0.0));

                    assert_eq!(
                        struck,
                        Some(SurfaceTag::Player(leg)),
                        "leaning {side:?} at yaw {yaw}: a shot at the top of the {leg:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn level_shots_across_the_hips_all_hit_a_part_while_the_lean_is_released() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let mut sim = leaned_player(0.0, side);
            let mut previous = sim.player_lean().amount();
            let mut now = previous;
            while now.abs() > 0.5 {
                previous = now;
                sim.tick(&leaning(None), DT);
                now = sim.player_lean().amount();
            }
            // The world holds the lean of one of the two ticks (which one is the physics
            // world's business); a shot inside the band of both must hit either way.
            let (_, top_before) = hip_band(&volumes_leaning(previous, sim.lean_tuning()));
            let (_, top_now) = hip_band(&volumes_leaning(now, sim.lean_tuning()));
            let top = top_before.min(top_now);
            let mut misses = Vec::new();

            for column in 0..88 {
                let x = -0.2175 + 0.005 * column as f32;
                let mut y = -0.10 + 0.0005;
                while y < top - 0.0005 {
                    let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                    if !matches!(struck, Some(SurfaceTag::Player(_))) {
                        misses.push((x, y, struck));
                    }
                    y += 0.001;
                }
            }

            assert!(
                misses.is_empty(),
                "{side:?}, released from {previous} to {now}: {} shots passed through, \
                 first {:?}, last {:?}",
                misses.len(),
                misses.first(),
                misses.last()
            );
        }
    }

    /// An open-ground sim with a ball dropped high overhead, so it falls through every tick.
    fn sim_with_a_falling_ball() -> (SearchlightSim, moho_physics::LooseId) {
        let mut sim = open_sim();
        let mut spawn =
            moho_physics::LooseSpawn::new(moho_physics::LooseShape::Sphere { radius: 0.2 }, 1.0);
        spawn.position = Vec3::new(4.0, 50.0, 4.0);
        let ball = sim.world.spawn_loose(&spawn);
        (sim, ball)
    }

    /// Everything the world holds that moves, as `sim` has it now.
    fn dynamic_state(
        sim: &SearchlightSim,
        ball: moho_physics::LooseId,
    ) -> (
        CharacterState,
        moho_physics::LooseState,
        moho_physics::LoosePoses,
    ) {
        (
            sim.player(),
            sim.world.loose(ball).expect("the ball is in the world"),
            sim.world
                .loose_poses(ball)
                .expect("the ball is in the world"),
        )
    }

    #[test]
    fn starting_and_ending_a_lean_advance_the_world_no_extra_tick() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let (mut leaner, ball) = sim_with_a_falling_ball();
            let (mut stander, _) = sim_with_a_falling_ball();
            // The lean starts on tick 0 and, after 10 ticks held, ends once the blend is back
            // at upright.
            let mut ticks = 0;
            let mut ended = false;
            let mut started_or_ended_ticks = 0;

            while ticks < 60 {
                let want = if ticks < 10 { Some(side) } else { None };
                let before = leaner.player_lean().amount();
                leaner.tick(&leaning(want), DT);
                stander.tick(&idle(), DT);
                ticks += 1;
                let after = leaner.player_lean().amount();
                if (before == 0.0) != (after == 0.0) {
                    started_or_ended_ticks += 1;
                    ended |= after == 0.0;
                }

                assert_eq!(
                    dynamic_state(&leaner, ball),
                    dynamic_state(&stander, ball),
                    "{side:?}, tick {ticks}: lean {before} -> {after}"
                );
            }

            assert!(ended, "{side:?}: the lean never came back to upright");
            assert_eq!(started_or_ended_ticks, 2, "{side:?}: one start and one end");
        }
    }

    proptest::proptest! {
        #[test]
        fn the_hip_piece_covers_every_point_between_the_legs_and_the_leaned_upper_body(
            amount in -1.0f32..=1.0,
            across in -1.0f32..=1.0,
            up in 0.0f32..=1.0,
            depth in -1.0f32..=1.0,
        ) {
            let tuning = test_config(rifle_with(5), vec![]).lean;
            let volumes = volumes_leaning(amount, &tuning);
            let (low, high) = hip_band(&volumes);
            let point = Vec3::new(across * 0.22, low + up * (high - low), depth * 0.09);

            let piece = hip_piece(&volumes);
            let local = piece.rotation.inverse() * (point - piece.offset);

            proptest::prop_assert_eq!(piece.tag, SurfaceTag::Player(BodyPart::Torso).into());
            proptest::prop_assert!(
                local.abs().cmple(piece.half_extents + Vec3::splat(1e-4)).all(),
                "amount {amount}: {point:?} is outside the piece {piece:?}"
            );
        }
    }

    #[test]
    fn the_hip_piece_follows_legs_that_are_rotated() {
        let mut volumes = player_hit_volumes();
        for part in [BodyPart::LeftLeg, BodyPart::RightLeg] {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");
            volumes[slot].rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        }
        let legs = [
            volume_of(&volumes, BodyPart::LeftLeg),
            volume_of(&volumes, BodyPart::RightLeg),
        ];
        let corners = |leg: HitVolume| {
            let half = leg.half_extents;
            [-1.0_f32, 1.0]
                .into_iter()
                .flat_map(move |x| {
                    [-1.0_f32, 1.0].into_iter().flat_map(move |y| {
                        [-1.0_f32, 1.0].into_iter().map(move |z| {
                            leg.offset
                                + leg.rotation * Vec3::new(x * half.x, y * half.y, z * half.z)
                        })
                    })
                })
                .collect::<Vec<_>>()
        };
        let top_of = |leg: HitVolume| corners(leg).iter().map(|c| c.y).fold(f32::MIN, f32::max);
        let thickness_of = |leg: HitVolume| {
            corners(leg)
                .iter()
                .map(|c| (c.z - leg.offset.z).abs())
                .fold(f32::MIN, f32::max)
        };
        let outer_left = legs
            .iter()
            .flat_map(|&leg| corners(leg))
            .map(|c| c.x)
            .fold(f32::MAX, f32::min);
        let outer_right = legs
            .iter()
            .flat_map(|&leg| corners(leg))
            .map(|c| c.x)
            .fold(f32::MIN, f32::max);
        let lowest_top = legs.iter().map(|&leg| top_of(leg)).fold(f32::MAX, f32::min);
        let thinnest = legs
            .iter()
            .map(|&leg| thickness_of(leg))
            .fold(f32::MAX, f32::min);
        let tolerance = 1e-4;

        let piece = hip_piece(&volumes);

        assert!(
            piece.offset.y - piece.half_extents.y <= lowest_top + tolerance,
            "the piece starts at {} but the rotated legs end at {lowest_top}: {piece:?}",
            piece.offset.y - piece.half_extents.y
        );
        assert!(
            piece.offset.x - piece.half_extents.x <= outer_left + tolerance
                && piece.offset.x + piece.half_extents.x >= outer_right - tolerance,
            "the piece does not span the legs' x edges {outer_left}..{outer_right}: {piece:?}"
        );
        assert!(
            piece.half_extents.z <= thinnest + tolerance,
            "the piece is {} deep but the legs are only {thinnest} thick: {piece:?}",
            piece.half_extents.z
        );
    }

    fn first_enemy_claim(sim: &SearchlightSim) -> Option<usize> {
        sim.targets[sim.dummy_count]
            .enemy
            .expect("the target is an enemy")
            .brain
            .claim()
    }

    /// The player at the origin facing +Z, a cover point 10 m ahead of the player and an enemy
    /// beside it, and a 3 m post across z in [2, 2.2] and x in [-0.35, -0.14]. Seen from the
    /// cover point, the post hides an eye leaned fully right (x -0.35) but neither an upright
    /// eye (x 0) nor a right arm leaned fully right (x -0.55), the part the enemies aim at.
    /// The enemy is put under fire while the player holds `side`; returns the cover point it
    /// then claims.
    fn cover_claimed_while(side: Option<LeanSide>) -> Option<usize> {
        let post = (Vec3::new(-0.35, 0.0, 2.0), Vec3::new(-0.14, 3.0, 2.2));
        let enemy = Vec3::new(4.0, 0.0, 10.0);
        let mut arena = (*arena_with(&[post], Vec3::ZERO, &[enemy], &[enemy])).clone();
        arena.covers = vec![Vec3::new(0.0, 0.0, 10.0)];
        let mut config = test_config(rifle_with(30), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.patrol_speed = 0.0;
        config.enemy_aim_at = BodyPart::RightArm;
        let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::Empty);
        hold(&mut sim, &leaning(side), SETTLE_TICKS);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        let from = sim.player().position;
        sim.apply_player_hit(0, BodyPart::Head, 1, from, from);

        sim.tick(&leaning(side), DT);

        first_enemy_claim(&sim)
    }

    #[test]
    fn cover_hides_from_the_leaned_eye() {
        let upright = cover_claimed_while(None);
        let leaned = cover_claimed_while(Some(LeanSide::Right));

        assert_eq!(upright, None, "the post leaves an upright eye a view");
        assert_eq!(leaned, Some(0), "the post hides the leaned eye");
    }

    /// The hit volume of dummy 0's `part`, in the body frame.
    fn dummy_volume(part: BodyPart) -> HitVolume {
        let tag = SurfaceTag::Part { target: 0, part };
        dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == tag.into())
            .expect("a volume per part")
    }

    /// A config whose only round flies with `ballistics`.
    fn with_ball(ballistics: Ballistics) -> SimConfig {
        let mut config = test_config(rifle_with(30), vec![]);
        config.rounds = BTreeMap::from([(
            ItemId::new("test_round"),
            RoundStats {
                ballistics,
                damage: 30,
            },
        )]);
        config
    }

    /// A sim on a long floor, the player at the origin facing +Z and one dummy `distance`
    /// metres ahead; the player's eye is level with the centre of the dummy's `part`.
    fn dummy_ahead(distance: f32, part: BodyPart, mut config: SimConfig) -> SearchlightSim {
        crate::test_support::set_eye_above_centre(&mut config, dummy_volume(part).offset.y);
        SearchlightSim::new(
            long_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, distance)],
            config,
        )
    }

    /// Ticks `ticks` times, `first` on the first and nothing pressed after, with `first`'s host
    /// levels on every tick; returns each tick's feedback.
    fn fire_and_wait(
        sim: &mut SearchlightSim,
        first: SearchlightCommand,
        ticks: usize,
    ) -> Vec<Vec<Feedback>> {
        let rest = SearchlightCommand {
            fire: false,
            ..first
        };
        let mut script = vec![first];
        script.extend(std::iter::repeat_n(rest, ticks - 1));
        run(sim, &script)
    }

    /// Every hit in `ticks`: its tick, part and point.
    fn hits_in(ticks: &[Vec<Feedback>]) -> Vec<(usize, BodyPart, Vec3)> {
        ticks
            .iter()
            .enumerate()
            .flat_map(|(tick, feedback)| {
                feedback.iter().filter_map(move |fb| match fb {
                    Feedback::Hit { part, point, .. } => Some((tick, *part, *point)),
                    _ => None,
                })
            })
            .collect()
    }

    /// The tick of the first hit of a level shot at the torso of a dummy `distance` metres
    /// ahead.
    fn ticks_to_hit(distance: f32, config: SimConfig) -> usize {
        let mut sim = dummy_ahead(distance, BodyPart::Torso, config);

        let ticks = fire_and_wait(&mut sim, pull(), 60);

        hits_in(&ticks)
            .first()
            .unwrap_or_else(|| panic!("a round at {distance} m never hit: {ticks:?}"))
            .0
    }

    const BALL: Ballistics = crate::test_support::TEST_BALLISTICS;

    #[test]
    fn a_round_at_a_dummy_60_m_away_hits_its_torso_only_on_a_later_tick() {
        let mut sim = dummy_ahead(60.0, BodyPart::Torso, with_ball(BALL));

        let ticks = fire_and_wait(&mut sim, pull(), 12);

        assert!(ticks[0].contains(&Feedback::Fired), "{ticks:?}");
        let hits = hits_in(&ticks);
        assert!(
            hits.iter().all(|&(tick, _, _)| tick > 0),
            "a hit on the firing tick: {ticks:?}"
        );
        let (_, part, _) = *hits.first().expect("the round reaches the dummy");
        assert_eq!(part, BodyPart::Torso);
    }

    #[test]
    fn a_round_takes_more_ticks_to_a_dummy_60_m_away_than_to_one_20_m_away() {
        let near = ticks_to_hit(20.0, with_ball(BALL));
        let far = ticks_to_hit(60.0, with_ball(BALL));

        assert!(near >= 1, "the near round hit on the firing tick");
        assert!(far > near, "near {near} ticks, far {far} ticks");
    }

    #[test]
    fn the_faster_of_two_rounds_hits_a_dummy_60_m_away_first() {
        let fast = ticks_to_hit(60.0, with_ball(BALL));
        let slow = ticks_to_hit(
            60.0,
            with_ball(Ballistics {
                muzzle_velocity: 400.0,
                ..BALL
            }),
        );

        assert!(
            fast < slow,
            "940 m/s took {fast} ticks, 400 m/s took {slow}"
        );
    }

    #[test]
    fn the_round_with_more_drag_hits_a_dummy_60_m_away_later() {
        let free = ticks_to_hit(60.0, with_ball(Ballistics { drag: 0.0, ..BALL }));
        let dragged = ticks_to_hit(60.0, with_ball(Ballistics { drag: 5.0, ..BALL }));

        assert_eq!(free, 4, "without drag the round covers 15.7 m a tick");
        assert_eq!(dragged, 5, "at 5/s the round has slowed to 61 m by tick 5");
    }

    fn with_round(ballistics: Ballistics, damage: u32) -> SimConfig {
        let mut config = with_ball(ballistics);
        set_round_damage(&mut config, damage);
        config
    }

    /// Health of dummy 0 after `fire` was pulled at its `part`, `distance` metres ahead.
    fn dummy_health_after_a_shot(
        distance: f32,
        part: BodyPart,
        config: SimConfig,
        fire: SearchlightCommand,
    ) -> u32 {
        let mut sim = dummy_ahead(distance, part, config);

        fire_and_wait(&mut sim, fire, 60);

        sim.dummy_body(0).expect("dummy 0 exists").health()
    }

    /// A pull with the gravity of rounds off, so a round arrives at the speed it left at.
    fn pull_without_gravity() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            round_gravity: GravityScale::new(0.0).expect("a valid scale"),
            ..idle()
        }
    }

    #[test]
    fn a_torso_hit_at_90_m_takes_less_health_than_one_at_10_m() {
        let near = dummy_health_after_a_shot(10.0, BodyPart::Torso, with_ball(BALL), pull());
        let far = dummy_health_after_a_shot(90.0, BodyPart::Torso, with_ball(BALL), pull());

        assert!(
            (70..=71).contains(&near),
            "a round at about 924 m/s does about 30, left {near}"
        );
        assert_eq!(far, 73, "a round at about 840 m/s does 27 of 30");
    }

    #[test]
    fn a_round_just_above_the_minimum_speed_does_at_least_1_damage() {
        let slowing = Ballistics {
            muzzle_velocity: 1000.0,
            drag: 53.4,
        };

        let health =
            dummy_health_after_a_shot(1.5, BodyPart::Torso, with_round(slowing, 4), pull());

        assert_eq!(health, 99, "arriving at about 110 m/s, 4 scales to 0.44");
    }

    #[test]
    fn head_and_torso_hits_at_the_same_speed_differ_as_body_rules_say() {
        let halving = Ballistics {
            muzzle_velocity: 1000.0,
            drag: 30.0,
        };
        let status_and_health = |part: BodyPart| {
            let mut sim = dummy_ahead(5.0, part, with_round(halving, 30));
            fire_and_wait(&mut sim, pull(), 60);
            let body = sim.dummy_body(0).expect("dummy 0 exists");
            (body.health(), body.status(BodyPart::Head))
        };

        let head = status_and_health(BodyPart::Head);
        let torso = status_and_health(BodyPart::Torso);

        assert_eq!(torso, (85, Some(50)), "half speed does 15 to the torso");
        assert_eq!(
            head,
            (85, Some(35)),
            "and the same 15 to the head's pool too"
        );
    }

    #[test]
    fn two_rounds_with_different_damage_each_do_their_own() {
        let flat = Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        };

        let light = dummy_health_after_a_shot(
            10.0,
            BodyPart::Torso,
            with_round(flat, 20),
            pull_without_gravity(),
        );
        let heavy = dummy_health_after_a_shot(
            10.0,
            BodyPart::Torso,
            with_round(flat, 40),
            pull_without_gravity(),
        );

        assert_eq!(light, 80);
        assert_eq!(heavy, 60);
    }

    fn simple_pull() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            simple: true,
            ..idle()
        }
    }

    /// `config` with a barrel of `factor`.
    fn with_barrel(mut config: SimConfig, factor: f32) -> SimConfig {
        config.muzzle_velocity_factor = VelocityFactor::try_from(factor).expect("a valid factor");
        config
    }

    /// A round of `muzzle_velocity` that sheds no speed, with `damage`.
    fn undragged(muzzle_velocity: f32, damage: u32) -> SimConfig {
        with_round(
            Ballistics {
                muzzle_velocity,
                drag: 0.0,
            },
            damage,
        )
    }

    /// The speed of the one round in the air right after a pull.
    fn launch_speed(config: SimConfig) -> f32 {
        let mut sim = dummy_ahead(60.0, BodyPart::Torso, config);

        sim.tick(&pull(), DT);

        let rounds = sim.rounds_in_flight();
        assert_eq!(rounds.len(), 1, "one pull sends one round");
        rounds[0].flight.velocity.length()
    }

    #[test]
    fn a_round_leaves_the_barrel_at_its_muzzle_velocity_times_the_barrel_factor() {
        let cases = [(None, 900.0), (Some(0.8), 720.0), (Some(1.1), 990.0)];
        for (factor, expected) in cases {
            let config = match factor {
                Some(factor) => with_barrel(undragged(900.0, 30), factor),
                None => undragged(900.0, 30),
            };

            let speed = launch_speed(config);

            assert!(
                (speed - expected).abs() < 0.01,
                "factor {factor:?} left at {speed} m/s, not {expected}"
            );
        }
    }

    #[test]
    fn a_0_8_barrel_hits_a_torso_at_point_blank_for_24_not_30_in_flight() {
        let health = dummy_health_after_a_shot(
            1.5,
            BodyPart::Torso,
            with_barrel(undragged(900.0, 30), 0.8),
            pull_without_gravity(),
        );

        assert_eq!(health, 76, "30 scaled by 720/900 is 24");
    }

    #[test]
    fn a_0_8_barrel_hits_a_torso_for_24_under_simple_at_any_range() {
        for distance in [1.5, 10.0, 90.0] {
            let health = dummy_health_after_a_shot(
                distance,
                BodyPart::Torso,
                with_barrel(undragged(900.0, 30), 0.8),
                simple_pull(),
            );

            assert_eq!(health, 76, "{distance} m");
        }
    }

    #[test]
    fn a_1_1_barrel_never_hits_for_more_than_the_rounds_own_damage_in_flight() {
        let health = dummy_health_after_a_shot(
            1.5,
            BodyPart::Torso,
            with_barrel(undragged(900.0, 30), 1.1),
            pull_without_gravity(),
        );

        assert_eq!(health, 70, "the ratio is capped at 1");
    }

    #[test]
    fn a_1_1_barrel_never_hits_for_more_than_the_rounds_own_damage_under_simple() {
        let health = dummy_health_after_a_shot(
            1.5,
            BodyPart::Torso,
            with_barrel(undragged(900.0, 30), 1.1),
            simple_pull(),
        );

        assert_eq!(health, 70, "the ratio is capped at 1");
    }

    /// The damage a level pull does to a torso `distance` metres ahead, and the height the
    /// round struck it at.
    fn torso_strike(distance: f32, config: SimConfig) -> (u32, f32) {
        let mut sim = dummy_ahead(distance, BodyPart::Torso, config);

        let ticks = fire_and_wait(&mut sim, pull(), 60);

        let hits = hits_in(&ticks);
        let (_, _, point) = *hits
            .first()
            .unwrap_or_else(|| panic!("a round at {distance} m never hit: {ticks:?}"));
        let health = sim.dummy_body(0).expect("dummy 0 exists").health();
        (100 - health, point.y)
    }

    #[test]
    fn at_long_range_a_1_1_barrel_round_drops_less_and_does_at_least_as_much_damage() {
        let dragged = Ballistics {
            muzzle_velocity: 900.0,
            drag: 1.0,
        };

        let (plain_damage, plain_height) =
            torso_strike(90.0, with_barrel(with_round(dragged, 30), 1.0));
        let (long_damage, long_height) =
            torso_strike(90.0, with_barrel(with_round(dragged, 30), 1.1));

        assert!(
            long_height > plain_height,
            "1.1 struck at {long_height}, 1.0 at {plain_height}"
        );
        assert!(
            long_damage >= plain_damage,
            "1.1 did {long_damage}, 1.0 did {plain_damage}"
        );
        assert!(long_damage <= 30, "never above the round's own damage");
    }

    #[test]
    fn under_simple_dummies_at_10_and_90_m_lose_the_same_health() {
        let config = || with_round(BALL, 40);

        let near = dummy_health_after_a_shot(10.0, BodyPart::Torso, config(), simple_pull());
        let far = dummy_health_after_a_shot(90.0, BodyPart::Torso, config(), simple_pull());

        assert_eq!(near, 60, "the round's full damage");
        assert_eq!(far, 60, "at any distance");
    }

    #[test]
    fn under_simple_a_head_hit_does_the_rounds_damage_to_health_and_the_head_pool() {
        for damage in [1, 7] {
            let mut sim = dummy_ahead(90.0, BodyPart::Head, with_round(BALL, damage));

            fire_and_wait(&mut sim, simple_pull(), 1);

            let body = sim.dummy_body(0).expect("dummy 0 exists");
            assert_eq!(body.health(), 100 - damage, "damage {damage}");
            assert_eq!(
                body.status(BodyPart::Head),
                Some(50 - damage),
                "damage {damage}"
            );
        }
    }

    #[test]
    fn under_simple_a_round_with_no_stats_hits_nothing_and_warns() {
        let mut config = with_ball(BALL);
        config.rounds.clear();
        let mut sim = dummy_ahead(10.0, BodyPart::Torso, config);

        let log = crate::test_support::logged(|| {
            fire_and_wait(&mut sim, simple_pull(), 5);
        });

        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 100);
        assert!(log.contains("test_round"), "{log}");
        assert!(log.contains("WARN"), "{log}");
    }

    #[test]
    fn a_round_falling_faster_than_its_muzzle_velocity_does_no_more_than_its_damage() {
        let slow = Ballistics {
            muzzle_velocity: 150.0,
            drag: 0.0,
        };
        let heavy_gravity = SearchlightCommand {
            fire: true,
            round_gravity: GravityScale::new(300.0).expect("a valid scale"),
            ..idle()
        };

        let mut config = with_round(slow, 30);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);

        let health = dummy_health_after_a_shot(2.0, BodyPart::Head, config, heavy_gravity);

        assert_eq!(
            health, 70,
            "the round arrives at about 158 m/s, an uncapped 32 damage"
        );
    }

    /// Fires level at a head 60 m away under `scale`; returns the aim point and the first strike.
    fn level_strike_on_a_head(scale: f32) -> (Vec3, (BodyPart, Vec3)) {
        let mut sim = dummy_ahead(60.0, BodyPart::Head, with_ball(BALL));
        let aim = sim.player_eye();
        let command = SearchlightCommand {
            fire: true,
            round_gravity: GravityScale::new(scale).expect("a valid scale"),
            ..idle()
        };
        let ticks = fire_and_wait(&mut sim, command, 60);
        let Some(&(_, part, point)) = hits_in(&ticks).first() else {
            panic!("scale {scale} hit nothing");
        };
        (aim, (part, point))
    }

    #[test]
    fn a_level_round_at_scale_0_strikes_the_head_at_the_aim_point() {
        let head_front = 60.0 - dummy_volume(BodyPart::Head).half_extents.z;

        let (aim, (part, point)) = level_strike_on_a_head(0.0);

        assert_eq!(part, BodyPart::Head);
        let expected = Vec3::new(aim.x, aim.y, head_front);
        assert!(
            point.distance(expected) < 0.01,
            "scale 0 struck {point}, not the aim point {expected}"
        );
    }

    #[test]
    fn a_level_round_at_scale_1_strikes_the_head_a_little_below_the_aim_point() {
        let (aim, (part, point)) = level_strike_on_a_head(1.0);

        assert_eq!(part, BodyPart::Head);
        let drop = aim.y - point.y;
        assert!(
            (0.02..0.035).contains(&drop),
            "scale 1 dropped {drop} m below the aim at {}",
            aim.y
        );
    }

    #[test]
    fn a_level_round_at_scale_30_strikes_below_the_head() {
        let (aim, (part, point)) = level_strike_on_a_head(30.0);

        let head_bottom = aim.y - dummy_volume(BodyPart::Head).half_extents.y;
        assert_ne!(part, BodyPart::Head);
        assert!(
            point.y < head_bottom,
            "scale 30 struck at {}, above the head's underside at {head_bottom}",
            point.y
        );
    }

    #[test]
    fn a_gravity_scale_of_30_leaves_the_world_gravity_and_jump_height_unchanged() {
        let jump_at = |scale: f32| {
            let mut sim = arena_sim(rifle_with(5), vec![]);
            let mut apex = f32::MIN;
            for tick in 0..90 {
                let command = SearchlightCommand {
                    movement: CharacterCommand {
                        jump: tick == 5,
                        ..CharacterCommand::default()
                    },
                    round_gravity: GravityScale::new(scale).expect("a valid scale"),
                    ..idle()
                };
                sim.tick(&command, DT);
                apex = apex.max(sim.player().position.y);
            }
            (apex, sim.world.gravity())
        };

        let (standard_apex, standard_world) = jump_at(1.0);
        let (heavy_apex, heavy_world) = jump_at(30.0);

        assert!(
            standard_apex > STAND_HEIGHT + 1.0,
            "the jump never left the floor: {standard_apex}"
        );
        assert_eq!(heavy_apex, standard_apex);
        assert_eq!(standard_world, 18.0);
        assert_eq!(heavy_world, 18.0);
    }

    #[test]
    fn a_round_into_open_sky_ends_and_none_stays_in_flight() {
        let look_up = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: 0.3,
                ..CharacterCommand::default()
            },
            ..idle()
        };
        let spent_at_once = Ballistics {
            muzzle_velocity: 150.0,
            drag: 30.0,
        };
        for (label, ballistics) in [("leaves the level", BALL), ("slows too far", spent_at_once)] {
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], with_ball(ballistics));
            sim.tick(&look_up, DT);
            sim.tick(&pull(), DT);
            let in_the_air = sim.rounds_in_flight().len();

            let mut after = Vec::new();
            for _ in 0..10 {
                sim.tick(&idle(), DT);
                after.extend(sim.drain_feedback());
            }

            assert_eq!(in_the_air, 1, "{label}: the shot put no round in the air");
            assert!(
                sim.rounds_in_flight().is_empty(),
                "{label}: still in flight after 10 ticks"
            );
            assert!(hits_in(&[after]).is_empty(), "{label}");
        }
    }

    /// Where the player's muzzle is now, as a shot fired this tick leaves it.
    fn muzzle_of(sim: &SearchlightSim) -> Vec3 {
        let state = sim.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        sim.muzzle_position(sim.player_eye(), forward)
    }

    #[test]
    fn a_round_fired_this_tick_is_traced_at_the_muzzle() {
        let mut sim = dummy_ahead(300.0, BodyPart::Torso, with_ball(BALL));

        sim.tick(&pull(), DT);

        let muzzle = muzzle_of(&sim);
        let toward_the_dummy = (sim.player_eye() + Vec3::Z * 300.0 - muzzle).normalize();
        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        assert_eq!(trace.from, muzzle);
        assert_eq!(trace.to, muzzle);
        assert!(!trace.ended);
        assert!(
            trace.heading.normalize().distance(toward_the_dummy) < 1e-3,
            "{:?}",
            trace.heading
        );
    }

    #[test]
    fn a_round_in_the_air_is_traced_from_where_it_was_to_where_it_got_under_one_id() {
        let mut sim = dummy_ahead(300.0, BodyPart::Torso, with_ball(BALL));
        sim.tick(&pull(), DT);
        let &[fired] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };

        let mut previous = fired;
        for tick in 1..=3 {
            sim.tick(&idle(), DT);

            let &[step] = sim.round_traces() else {
                panic!("tick {tick}: {:?}", sim.round_traces());
            };
            assert_eq!(step.id, fired.id, "tick {tick}");
            assert_eq!(step.from, previous.to, "tick {tick}");
            let travelled = step.to.z - step.from.z;
            assert!(
                (10.0..20.0).contains(&travelled),
                "tick {tick}: {travelled}"
            );
            assert!(!step.ended, "tick {tick}");
            assert!(
                step.heading.normalize().distance(Vec3::Z) < 1e-2,
                "tick {tick}: {:?}",
                step.heading
            );
            previous = step;
        }
    }

    #[test]
    fn two_rounds_in_the_air_are_traced_under_different_ids() {
        let mut sim = dummy_ahead(300.0, BodyPart::Torso, with_ball(BALL));
        let mut script = vec![pull()];
        script.extend([idle(); 4]);
        script.push(pull());

        run(&mut sim, &script);

        let &[older, newer] = sim.round_traces() else {
            panic!("expected two traces: {:?}", sim.round_traces());
        };
        assert_ne!(older.id, newer.id);
        assert_ne!(older.from, older.to, "the older round was stepped");
        assert_eq!(newer.from, newer.to, "the newer round was just fired");
    }

    #[test]
    fn a_round_that_hits_on_its_first_step_still_leaves_an_ended_trace() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
        let mut sim =
            SearchlightSim::new(world_with(&[floor, wall]), Vec3::ZERO, &[], with_ball(BALL));
        sim.tick(&pull(), DT);
        let muzzle = muzzle_of(&sim);
        let crosshair_point = Vec3::new(sim.player_eye().x, sim.player_eye().y, 3.0);

        sim.tick(&idle(), DT);

        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        assert!(trace.ended);
        assert_eq!(trace.from, muzzle);
        assert!(
            (trace.to.z - 3.0).abs() < 1e-2,
            "ended at {:?}, not on the wall's face",
            trace.to
        );
        assert!(
            trace
                .heading
                .normalize()
                .distance((crosshair_point - muzzle).normalize())
                < 1e-2
        );
        sim.tick(&idle(), DT);
        assert_eq!(sim.round_traces(), [], "the trace outlived its tick");
    }

    #[test]
    fn a_round_that_is_spent_or_leaves_ends_its_trace_once_and_then_none_remains() {
        let look_up = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: 0.3,
                ..CharacterCommand::default()
            },
            ..idle()
        };
        let spent_at_once = Ballistics {
            muzzle_velocity: 150.0,
            drag: 30.0,
        };
        for (label, ballistics) in [("leaves the level", BALL), ("slows too far", spent_at_once)] {
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], with_ball(ballistics));
            sim.tick(&look_up, DT);
            sim.tick(&pull(), DT);
            let mut seen = sim.round_traces().to_vec();

            for _ in 0..12 {
                sim.tick(&idle(), DT);
                seen.extend_from_slice(sim.round_traces());
            }

            let ended = seen.iter().filter(|trace| trace.ended).count();
            assert_eq!(ended, 1, "{label}: {seen:?}");
            assert!(seen.last().is_some_and(|trace| trace.ended), "{label}");
            assert!(seen.len() >= 2, "{label}: never traced in flight");
            assert!(
                seen.iter().all(|trace| trace.id == seen[0].id),
                "{label}: {seen:?}"
            );
            assert_eq!(sim.round_traces(), [], "{label}");
        }
    }

    #[test]
    fn a_restart_leaves_no_trace() {
        let mut sim = dummy_ahead(300.0, BodyPart::Torso, with_ball(BALL));
        sim.tick(&pull(), DT);
        sim.tick(&idle(), DT);
        assert_eq!(sim.round_traces().len(), 1, "no round was traced");
        sim.kill_player();
        let restart = SearchlightCommand {
            restart: true,
            ..idle()
        };

        sim.tick(&restart, DT);

        assert_eq!(sim.round_traces(), []);
    }

    #[test]
    fn a_dead_players_ticks_leave_no_stale_trace() {
        let mut sim = dummy_ahead(300.0, BodyPart::Torso, with_ball(BALL));
        sim.tick(&pull(), DT);
        sim.tick(&idle(), DT);
        assert_eq!(sim.round_traces().len(), 1, "no round was traced");
        sim.kill_player();

        sim.tick(&idle(), DT);

        assert_eq!(sim.round_traces(), []);
    }

    /// A standing veteran-proof setup: nothing in sight, nobody walks, nothing kills.
    fn standing_config() -> SimConfig {
        let mut config = test_config(rifle_with(30), vec![]);
        config.enemy.patrol_speed = 0.0;
        config.enemy.sight_range = 0.5;
        config.enemy.damage = 1;
        config.body.max_health = 1_000_000;
        config
    }

    #[test]
    fn a_round_passing_a_veteran_60_m_away_puts_it_under_fire_on_the_passing_tick() {
        let enemy = Vec3::new(0.0, 0.0, 30.0);
        let arena = arena_on(100.0, &[], Vec3::new(0.0, 0.0, -30.0), &[enemy], &[enemy]);
        let mut sim = SearchlightSim::with_start(arena, standing_config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Veteran)
            .expect("the marker is free");
        let one_metre_wide = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: -(1.0_f32 / 60.0).asin(),
                ..CharacterCommand::default()
            },
            fire: true,
            ..idle()
        };

        let mut under_fire = Vec::new();
        let mut from = Vec3::ZERO;
        for tick in 0..8 {
            sim.tick(&if tick == 0 { one_metre_wide } else { idle() }, DT);
            if tick == 0 {
                from = sim.player().position;
            }
            under_fire.push(sim.targets[sim.dummy_count].under_fire);
        }

        assert!(
            under_fire[..4].iter().all(Option::is_none),
            "put under fire before the round got there: {under_fire:?}"
        );
        assert_eq!(under_fire[4], Some(from), "{under_fire:?}");
    }

    #[test]
    fn a_player_who_strafes_while_the_round_flies_is_still_seen_from_where_he_fired() {
        let enemy = Vec3::new(0.0, 0.0, 30.0);
        let arena = arena_on(100.0, &[], Vec3::new(0.0, 0.0, -30.0), &[enemy], &[enemy]);
        let mut sim = SearchlightSim::with_start(arena, standing_config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Veteran)
            .expect("the marker is free");
        let one_metre_wide = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: -(1.0_f32 / 60.0).asin(),
                ..CharacterCommand::default()
            },
            fire: true,
            ..idle()
        };
        let strafe = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            ..idle()
        };

        let mut under_fire = Vec::new();
        let mut positions = Vec::new();
        for tick in 0..8 {
            sim.tick(&if tick == 0 { one_metre_wide } else { strafe }, DT);
            positions.push(sim.player().position);
            under_fire.push(sim.targets[sim.dummy_count].under_fire);
        }

        let fired_from = positions[0];
        let at_arrival = positions[4];
        assert!(
            fired_from.distance(at_arrival) > 0.05,
            "the player barely moved: {fired_from} to {at_arrival}"
        );
        assert_eq!(under_fire[4], Some(fired_from), "{under_fire:?}");
    }

    #[test]
    fn a_round_meets_the_enemy_where_it_stands_after_this_ticks_movement() {
        // The enemy walks across the line of fire at a steady pace. It stands within 0.12 m of
        // the line (the torso box's half width, the enemy facing along x) after the arrival
        // tick's move and outside that after the tick before, so only this tick's position hits.
        const HALF_WIDTH: f32 = 0.12;
        const WARM_UP: usize = 30;
        const ARRIVAL: usize = WARM_UP + 2;
        let build = |start_x: f32| {
            let start = Vec3::new(start_x, 0.0, 20.0);
            let arena = arena_on(
                100.0,
                &[],
                Vec3::ZERO,
                &[start],
                &[Vec3::new(-40.0, 0.0, 20.0)],
            );
            let mut config = standing_config();
            crate::test_support::muzzle_on_the_eye_axis(&mut config);
            config.enemy.patrol_speed = 4.0;
            crate::test_support::set_eye_above_centre(
                &mut config,
                dummy_volume(BodyPart::Torso).offset.y,
            );
            let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
            sim.spawn_enemy(0, Grade::Veteran)
                .expect("the marker is free");
            sim
        };
        let mut control = build(0.0);
        let walked: Vec<f32> = (0..=ARRIVAL)
            .map(|_| {
                control.tick(&idle(), DT);
                control.enemy_state(0).expect("the enemy lives").position.x
            })
            .collect();
        let (before, now) = (walked[ARRIVAL - 1], walked[ARRIVAL]);
        assert!(before - now > 0.03, "the enemy barely walked: {walked:?}");
        let start_x = HALF_WIDTH - (before + now) / 2.0;
        let mut sim = build(start_x);
        let script: Vec<SearchlightCommand> = (0..=ARRIVAL)
            .map(|tick| if tick == WARM_UP { pull() } else { idle() })
            .collect();

        let ticks = run(&mut sim, &script);

        let hits = hits_in(&ticks);
        assert!(
            matches!(hits[..], [(ARRIVAL, _, _)]),
            "start {start_x}, last tick {} and this tick {} either side of {HALF_WIDTH}: {hits:?}",
            start_x + before,
            start_x + now,
        );
    }

    #[test]
    fn rounds_in_flight_when_the_player_dies_hit_nothing_after_the_restart() {
        let mut sim = dummy_ahead(60.0, BodyPart::Torso, with_ball(BALL));
        let fired = run(&mut sim, &[pull()]);
        assert!(fired[0].contains(&Feedback::Fired), "{fired:?}");
        assert_eq!(sim.rounds_in_flight().len(), 1, "no round was in flight");
        sim.kill_player();
        let restart = SearchlightCommand {
            restart: true,
            ..idle()
        };

        sim.tick(&restart, DT);
        let after = run(&mut sim, &[idle(); 30]);

        assert!(sim.rounds_in_flight().is_empty());
        assert_eq!(hits_in(&after), []);
        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 100);
    }

    #[test]
    fn under_simple_a_head_60_m_away_is_hit_on_the_firing_tick_at_the_aim_point_at_scale_30() {
        let mut sim = dummy_ahead(60.0, BodyPart::Head, with_ball(BALL));
        let aim = sim.player_eye();
        let simple = SearchlightCommand {
            fire: true,
            simple: true,
            round_gravity: GravityScale::new(30.0).expect("a valid scale"),
            ..idle()
        };

        let ticks = fire_and_wait(&mut sim, simple, 1);

        let hits = hits_in(&ticks);
        let &[(0, BodyPart::Head, point)] = &hits[..] else {
            panic!("expected one head hit on tick 0: {ticks:?}");
        };
        let head_front = 60.0 - dummy_volume(BodyPart::Head).half_extents.z;
        let expected = Vec3::new(aim.x, aim.y, head_front);
        assert!(point.distance(expected) < 0.01, "{point} vs {expected}");
        assert!(sim.rounds_in_flight().is_empty());
    }

    /// Every impact in `ticks`: its tick, point and normal.
    fn impacts_in(ticks: &[Vec<Feedback>]) -> Vec<(usize, Vec3, Vec3)> {
        ticks
            .iter()
            .enumerate()
            .flat_map(|(tick, feedback)| {
                feedback.iter().filter_map(move |fb| match fb {
                    Feedback::Impact { point, normal } => Some((tick, *point, *normal)),
                    _ => None,
                })
            })
            .collect()
    }

    /// A wall 3 m ahead of the player at the origin, facing the player.
    const WALL_AHEAD: (Vec3, Vec3) = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));

    #[test]
    fn a_round_striking_a_wall_reports_an_impact_with_the_wall_s_normal() {
        let mut sim = control_sim(&[WALL_AHEAD], &[]);

        let ticks = fire_and_wait(&mut sim, pull(), 30);

        let impacts = impacts_in(&ticks);
        let &[(_, point, normal)] = &impacts[..] else {
            panic!("expected one impact: {ticks:?}");
        };
        assert!((point.z - 3.0).abs() < 0.05, "{point}");
        assert!(point.x.abs() < 0.05, "{point}");
        assert!(normal.distance(Vec3::NEG_Z) < 1e-3, "{normal}");
    }

    #[test]
    fn a_floor_impact_and_a_body_hit_on_one_tick_report_one_impact() {
        let mut sim = dummy_ahead(60.0, BodyPart::Torso, with_ball(BALL));
        let look_down_and_pull = SearchlightCommand {
            fire: true,
            movement: CharacterCommand {
                pitch_delta: -1.0,
                ..CharacterCommand::default()
            },
            ..idle()
        };
        let mut script = vec![pull(), idle(), idle(), look_down_and_pull];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        let hits: Vec<_> = hits_in(&ticks).iter().map(|hit| hit.0).collect();
        let impacts: Vec<_> = impacts_in(&ticks).iter().map(|hit| hit.0).collect();
        assert_eq!(hits, [4], "{ticks:?}");
        assert_eq!(impacts, [4], "{ticks:?}");
    }

    #[test]
    fn a_strike_on_a_control_reports_an_impact_with_its_point_and_normal() {
        for simple in [false, true] {
            let mut sim = control_sim(&[], &[post_at(3.0)]);
            let first = SearchlightCommand { simple, ..pull() };

            let ticks = fire_and_wait(&mut sim, first, 30);

            let impacts = impacts_in(&ticks);
            let &[(_, point, normal)] = &impacts[..] else {
                panic!("simple {simple}: expected one impact: {ticks:?}");
            };
            assert!((point.z - 3.0).abs() < 0.05, "simple {simple}: {point}");
            assert!(
                normal.distance(Vec3::NEG_Z) < 1e-3,
                "simple {simple}: {normal}"
            );
        }
    }

    #[test]
    fn under_simple_a_wall_strike_reports_an_impact() {
        let mut sim = control_sim(&[WALL_AHEAD], &[]);
        let simple = SearchlightCommand {
            simple: true,
            ..pull()
        };

        let ticks = fire_and_wait(&mut sim, simple, 1);

        let impacts = impacts_in(&ticks);
        let &[(0, point, normal)] = &impacts[..] else {
            panic!("expected one impact on the firing tick: {ticks:?}");
        };
        assert!((point.z - 3.0).abs() < 0.05, "{point}");
        assert!(normal.distance(Vec3::NEG_Z) < 1e-3, "{normal}");
    }

    #[test]
    fn a_body_strike_reports_no_impact() {
        for simple in [false, true] {
            let mut sim = dummy_ahead(10.0, BodyPart::Torso, with_ball(BALL));
            let first = SearchlightCommand { simple, ..pull() };

            let ticks = fire_and_wait(&mut sim, first, 30);

            assert!(
                !hits_in(&ticks).is_empty(),
                "simple {simple}: the dummy was never hit: {ticks:?}"
            );
            assert_eq!(impacts_in(&ticks), [], "simple {simple}");
        }
    }

    #[test]
    fn impacts_do_not_change_a_replay() {
        let script: Vec<_> = (0..40)
            .map(|tick| if tick % 10 == 0 { pull() } else { idle() })
            .collect();
        let mut draining = control_sim(&[WALL_AHEAD], &[]);
        let mut holding = control_sim(&[WALL_AHEAD], &[]);

        let drained: Vec<Feedback> = run(&mut draining, &script).into_iter().flatten().collect();
        for command in &script {
            holding.tick(command, DT);
        }
        let held = holding.drain_feedback();

        assert_eq!(
            impacts_in(std::slice::from_ref(&drained)).len(),
            4,
            "{drained:?}"
        );
        assert_eq!(drained, held);
        assert_eq!(draining.player(), holding.player());
    }

    #[test]
    fn under_simple_a_dummy_250_m_away_is_hit_on_the_firing_tick() {
        let mut sim = dummy_ahead(250.0, BodyPart::Torso, with_ball(BALL));
        let simple = SearchlightCommand {
            fire: true,
            simple: true,
            ..idle()
        };

        let ticks = fire_and_wait(&mut sim, simple, 1);

        let hits = hits_in(&ticks);
        assert!(matches!(hits[..], [(0, BodyPart::Torso, _)]), "{ticks:?}");
    }

    /// The same fight, built afresh: enemies with aim error and a player firing off line.
    fn replay_fight() -> (SearchlightSim, Vec<SearchlightCommand>) {
        let arena = arena_on(
            100.0,
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(0.0, 0.0, 20.0)],
            &[Vec3::new(0.0, 0.0, 16.0)],
        );
        let mut config = test_config(rifle_with(30), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.body = BodyProfile {
            max_health: 1_000_000,
            head_status: 1_000_000,
            arm_status: 1_000_000,
            leg_status: 1_000_000,
        };
        config.enemy.aim_error = 0.03;
        config.enemy.sight_range = 60.0;
        config.enemy.seed = 5;
        config.enemy.damage = 1;
        // The fight replays enemy fire and hits; a kick would lift the player's shots off the
        // enemy and leave too few hits to compare.
        config.accuracy.kick_per_shot = 0.0;
        let yaw = [0.004_f32, -0.008, 0.008, -0.004];
        let script = (0..150)
            .map(|tick| SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: if tick % 4 == 0 {
                        yaw[(tick / 4) % 4]
                    } else {
                        0.0
                    },
                    ..CharacterCommand::default()
                },
                fire: tick % 4 == 0,
                ..idle()
            })
            .collect();
        (SearchlightSim::start(arena, config), script)
    }

    #[test]
    fn a_fight_with_rounds_in_flight_replays_every_feedback_tick_for_tick() {
        let (mut first, script) = replay_fight();
        let (mut second, _) = replay_fight();

        let once = run(&mut first, &script);
        let twice = run(&mut second, &script);

        let hits = hits_in(&once);
        assert!(hits.len() >= 3, "too few hits to mean anything: {hits:?}");
        assert!(
            once.iter()
                .flatten()
                .any(|fb| matches!(fb, Feedback::PlayerHit { .. })),
            "no enemy ever hit the player"
        );
        assert!(
            hits.iter().all(|&(_, _, point)| point != Vec3::ZERO),
            "{hits:?}"
        );
        assert_eq!(once, twice);
    }

    #[test]
    fn a_round_at_a_dummy_1_m_away_still_hits_on_the_next_tick() {
        let mut sim = dummy_ahead(1.0, BodyPart::Torso, with_ball(BALL));

        let ticks = fire_and_wait(&mut sim, pull(), 3);

        assert!(ticks[0].contains(&Feedback::Fired), "{ticks:?}");
        let ticks_hit: Vec<usize> = hits_in(&ticks).iter().map(|&(tick, _, _)| tick).collect();
        assert_eq!(ticks_hit, [1], "{ticks:?}");
    }

    #[test]
    fn a_round_near_missing_one_enemy_over_two_steps_counts_once() {
        // The enemy stands 1 m off the line at the point the round's second step ends, so the
        // second and third steps both pass it.
        let enemy = Vec3::new(-1.0, 0.0, 30.55);
        let arena = arena_on(100.0, &[], Vec3::ZERO, &[enemy], &[enemy]);
        let mut sim = SearchlightSim::with_start(arena, standing_config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Novice)
            .expect("the marker is free");

        run_until_settled(&mut sim, &pull());

        assert_eq!(sim.targets[sim.dummy_count].near_misses, 1);
    }

    #[test]
    fn a_round_fired_down_never_hits_the_shooter() {
        // The enemy stands 0.9 m from the player's axis: within a metre of a round that runs
        // down to the floor, but more than a metre from a round that stops at the eye.
        let enemy = Vec3::new(0.9, 0.0, 0.0);
        let arena = arena_on(100.0, &[], Vec3::ZERO, &[enemy], &[enemy]);
        let mut config = standing_config();
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.enemy.near_miss_radius = 1.0;
        let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
        sim.spawn_enemy(0, Grade::Novice)
            .expect("the marker is free");
        let look_down = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: -10.0,
                ..CharacterCommand::default()
            },
            ..idle()
        };
        sim.tick(&look_down, DT);

        run_until_settled(&mut sim, &pull());

        assert_eq!(sim.targets[sim.dummy_count].near_misses, 1);
    }

    #[test]
    fn a_round_leaving_the_flight_bounds_ends() {
        // The arena's bounds end 130 m out; a round's tenth step carries it from 130 m to 143 m
        // and it is gone after that.
        let dummy_at = |distance: f32| {
            let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
            arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, distance)];
            let mut config = with_ball(BALL);
            crate::test_support::set_eye_above_centre(
                &mut config,
                dummy_volume(BodyPart::Torso).offset.y,
            );
            SearchlightSim::with_start(Arc::new(arena), config, Start::AtMarkers)
        };
        let mut inside = dummy_at(125.0);
        let mut beyond = dummy_at(145.0);

        let reached = run_until_settled(&mut inside, &pull());
        let missed = run_until_settled(&mut beyond, &pull());

        assert_eq!(
            hits_in(&[reached]).len(),
            1,
            "the control dummy inside the bounds"
        );
        assert_eq!(hits_in(&[missed]), []);
        assert_eq!(beyond.dummy_body(0).expect("dummy 0 exists").health(), 100);
    }

    #[test]
    fn a_round_with_no_ballistics_entry_flies_nothing() {
        let mut config = test_config(rifle_with(5), vec![]);
        config.rounds.clear();
        let mut bare = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut control = arena_sim(rifle_with(5), vec![]);

        bare.tick(&pull(), DT);
        control.tick(&pull(), DT);

        assert_eq!(
            control.rounds_in_flight().len(),
            1,
            "the control flew nothing"
        );
        assert!(bare.rounds_in_flight().is_empty());
        assert_eq!(bare.drain_feedback(), [Feedback::Fired]);
    }

    use crate::input::InventoryCommand;
    use crate::mode::ArenaMode;
    use crate::test_support::{SEARCH_TICKS, wave_tuning};

    /// Where the enemy of a loot sim stands, and so lies once dead: 1.5 m ahead of the player.
    const BODY_AT: Vec3 = Vec3::new(0.0, 0.0, 1.5);

    fn two_magazines() -> Remains {
        Remains {
            carried: vec![Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 30))],
            ..Remains::default()
        }
    }

    fn rag() -> Item {
        Item::Other(ItemId::new("rag"))
    }

    /// Tuning where enemies stay put and see nothing, and each leaves `remains`.
    fn loot_config(remains: Remains) -> SimConfig {
        let mut config = test_config(rifle_with(30), vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = remains;
        config
    }

    fn loot_arena(boxes: &[(Vec3, Vec3)]) -> Arc<Arena> {
        arena_with(boxes, Vec3::ZERO, &[BODY_AT], &[Vec3::new(0.0, 0.0, 10.0)])
    }

    /// A sim with its one enemy standing 1.5 m ahead of the player, who faces +Z.
    fn loot_sim(config: SimConfig, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
        let mut sim = SearchlightSim::start(loot_arena(boxes), config);
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        sim
    }

    /// Like [`loot_sim`], with the enemy dead and its body lying where it stood.
    fn sim_with_a_body(config: SimConfig, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
        let mut sim = loot_sim(config, boxes);
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        sim
    }

    /// Tilts the view down so the use ray passes 0.3 m over the body's floor point.
    fn look_down_at_the_body(sim: &mut SearchlightSim) {
        let pitch = (sim.eye_height() - 0.3).atan2(BODY_AT.z);
        sim.tick(&turning(0.0, -pitch), DT);
        sim.drain_feedback();
    }

    fn using() -> SearchlightCommand {
        SearchlightCommand {
            use_pressed: true,
            ..SearchlightCommand::default()
        }
    }

    fn asking(command: InventoryCommand) -> SearchlightCommand {
        SearchlightCommand {
            inventory: Some(command),
            ..SearchlightCommand::default()
        }
    }

    fn taking_the_first_item() -> SearchlightCommand {
        asking(InventoryCommand::Move {
            from: Source::BodyCarried(0),
            to: Place::Inventory,
        })
    }

    fn backing_away() -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward: -1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    fn restart_now() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    fn opened(feedback: &[Feedback]) -> bool {
        feedback
            .iter()
            .any(|feedback| matches!(feedback, Feedback::SearchOpened { .. }))
    }

    /// Presses use on the first tick and then idles, up to `cap` ticks, until a tick reports the
    /// screen opening. Returns that tick's index and all the feedback up to it, drained.
    fn search(sim: &mut SearchlightSim, cap: usize) -> (Option<usize>, Vec<Feedback>) {
        let mut all = Vec::new();
        for tick in 0..cap {
            let command = if tick == 0 { using() } else { idle() };
            sim.tick(&command, DT);
            let feedback = sim.drain_feedback();
            let done = opened(&feedback);
            all.extend(feedback);
            if done {
                return (Some(tick), all);
            }
        }
        (None, all)
    }

    /// A sim whose search of the body finished and whose screen is open.
    fn looting_sim(config: SimConfig) -> SearchlightSim {
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);
        let (done, _) = search(&mut sim, 30);
        assert!(done.is_some(), "the search never finished");
        assert_eq!(sim.looting(), Some(0));
        sim
    }

    use crate::test_support::{carrying, weighing};

    /// A sim on open ground whose player carries `kg` against 30 kg of capacity.
    fn load_sim(kg: f32) -> SearchlightSim {
        let config = carrying(test_config(rifle_with(5), vec![]), kg);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    /// How far `sim`'s player gets over the next 60 ticks of walking forward.
    fn walked(sim: &mut SearchlightSim) -> f32 {
        let start = sim.player().position;
        hold(sim, &walking(None), 60);
        let end = sim.player().position;
        Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
    }

    fn movement_speed(sim: &SearchlightSim, source: SourceLabel) -> Vec<Verb> {
        explain(Stat::MovementSpeed, &sim.stat_contributions())
            .into_iter()
            .filter(|c| c.source == source)
            .map(|c| c.verb)
            .collect()
    }

    #[test]
    fn the_sim_reports_the_load_state_for_each_outline_row() {
        let expected = [
            (15.0, LoadState::Fine),
            (20.0, LoadState::Slowed),
            (25.0, LoadState::NoSprint),
            (30.0, LoadState::CannotMove),
        ];

        for (kg, state) in expected {
            let mut sim = load_sim(kg);
            sim.tick(&idle(), DT);

            assert_eq!(sim.load_kg(), kg);
            assert_eq!(sim.stat(Stat::CarryCapacity), 30.0);
            assert_eq!(sim.load_state(), state, "{kg} kg of 30");
        }
    }

    #[test]
    fn a_slowed_player_covers_less_ground() {
        let mut free = load_sim(0.0);
        let fine = walked(&mut free);
        for kg in [20.0, 25.0] {
            let mut sim = load_sim(kg);

            let slowed = walked(&mut sim);

            assert!(fine > 1.0, "the unloaded player barely moved: {fine}");
            assert!(slowed < fine * 0.8, "{kg} kg: {slowed} m vs {fine} m");
            assert!(slowed > fine * 0.6, "{kg} kg: {slowed} m vs {fine} m");
            assert_eq!(
                sim.max_speed(),
                4.0,
                "the walking speed itself is unchanged"
            );
        }
    }

    #[test]
    fn a_player_below_the_slowed_threshold_walks_at_full_speed() {
        let mut free = load_sim(0.0);
        let mut light = load_sim(15.0);

        let fine = walked(&mut free);
        let loaded = walked(&mut light);

        assert!((fine - loaded).abs() < 1e-3, "{loaded} m vs {fine} m");
    }

    #[test]
    fn a_red_player_does_not_move() {
        let mut sim = load_sim(30.0);

        let moved = walked(&mut sim);

        assert!(moved < 0.01, "a player at 30 of 30 kg moved {moved} m");
    }

    #[test]
    fn a_slowed_player_lists_load_among_the_movement_speed_contributions() {
        let mut slowed = load_sim(20.0);
        let mut fine = load_sim(15.0);
        slowed.tick(&idle(), DT);
        fine.tick(&idle(), DT);

        assert_eq!(
            movement_speed(&slowed, SourceLabel::Load),
            [Verb::Scale(0.7)]
        );
        assert_eq!(movement_speed(&fine, SourceLabel::Load), []);
        assert!((slowed.stat(Stat::MovementSpeed) - 0.7).abs() < 1e-5);
        assert_eq!(fine.stat(Stat::MovementSpeed), 1.0);
    }

    #[test]
    fn a_held_lean_is_a_stance_scale_on_movement_speed() {
        let mut leaning_sim = load_sim(0.0);
        let mut upright = load_sim(0.0);
        leaning_sim.tick(&walking(Some(LeanSide::Left)), DT);
        upright.tick(&walking(None), DT);

        assert_eq!(
            movement_speed(&leaning_sim, SourceLabel::Stance),
            [Verb::Scale(0.5)]
        );
        assert_eq!(movement_speed(&upright, SourceLabel::Stance), []);
    }

    #[test]
    fn a_slowed_leaning_player_moves_at_both_scales_multiplied() {
        let mut sim = load_sim(20.0);

        sim.tick(&walking(Some(LeanSide::Left)), DT);

        assert!((sim.stat(Stat::MovementSpeed) - 0.35).abs() < 1e-5);
    }

    /// A sim on a long floor whose player carries `kg` against 30 kg of capacity, with room to
    /// run for several seconds.
    fn stamina_sim(kg: f32) -> SearchlightSim {
        let config = carrying(test_config(rifle_with(5), vec![]), kg);
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    /// [`stamina_sim`] started at (10, 0, 10) instead of the origin. From exactly the origin a
    /// back-and-left run stops after about 0.25 m, and a start 1 mm off it does not: a contact
    /// artifact of the player's hull against the `long_floor` surface at that one spot (open
    /// floor on every side; the floor spans x -30..30, z -30..400), not a movement rule.
    fn clear_floor_sim(kg: f32) -> SearchlightSim {
        let config = carrying(test_config(rifle_with(5), vec![]), kg);
        SearchlightSim::new(long_floor(), Vec3::new(10.0, 0.0, 10.0), &[], config)
    }

    /// [`stamina_sim`] with no load, recovering `recovery_per_second` and restarting a sprint at
    /// `restart_fraction` of the pool.
    fn stamina_sim_tuned(recovery_per_second: f32, restart_fraction: f32) -> SearchlightSim {
        let mut config = test_config(rifle_with(5), vec![]);
        config.carry.player.recovery_per_second = recovery_per_second;
        config.carry.player.restart_fraction = restart_fraction;
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    /// Holding `forward` and `right` input, with `sprint` held or not and `lean` held.
    fn moving(
        forward: f32,
        right: f32,
        lean: Option<LeanSide>,
        sprint: bool,
    ) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward,
                right,
                ..CharacterCommand::default()
            },
            lean,
            sprint,
            ..SearchlightCommand::default()
        }
    }

    /// How far `sim`'s player gets over `ticks` ticks of `command`.
    fn covered(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) -> f32 {
        let start = sim.player().position;
        hold(sim, command, ticks);
        let end = sim.player().position;
        Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
    }

    fn ground_speed(sim: &SearchlightSim) -> f32 {
        let velocity = sim.player().velocity;
        Vec2::new(velocity.x, velocity.z).length()
    }

    #[test]
    fn sprinting_forward_outruns_walking() {
        let mut walker = stamina_sim(0.0);
        let mut runner = stamina_sim(0.0);

        let walked = covered(&mut walker, &moving(1.0, 0.0, None, false), 60);
        let sprinted = covered(&mut runner, &moving(1.0, 0.0, None, true), 60);

        assert!(walked > 1.0, "the walker barely moved: {walked}");
        assert!(
            sprinted > walked * 1.5,
            "{sprinted} m vs {walked} m walking"
        );
        assert!(
            (ground_speed(&walker) - 4.0).abs() < 0.1,
            "walking is the 4 m/s walk speed, got {}",
            ground_speed(&walker)
        );
        assert!(
            (ground_speed(&runner) - 7.0).abs() < 0.1,
            "sprinting is the 7 m/s sprint speed, got {}",
            ground_speed(&runner)
        );
        assert!(
            (runner.stamina() - 4.0).abs() < 0.05,
            "a second of sprint costs a second of the 5 s pool, got {}",
            runner.stamina()
        );
        assert_eq!(walker.stamina(), 5.0, "walking drains nothing");
    }

    #[test]
    fn strafing_jogs_and_sprints_and_sprint_drains() {
        for (forward, right) in [(0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0)] {
            let mut jogger = stamina_sim(0.0);
            let mut runner = stamina_sim(0.0);

            hold(&mut jogger, &moving(forward, right, None, false), 60);
            hold(&mut runner, &moving(forward, right, None, true), 60);

            assert!(
                (ground_speed(&jogger) - 4.0).abs() < 0.1,
                "({forward}, {right}): jogging is the 4 m/s jog, got {}",
                ground_speed(&jogger)
            );
            assert!(
                (ground_speed(&runner) - 7.0).abs() < 0.1,
                "({forward}, {right}): sprinting is the 7 m/s sprint, got {}",
                ground_speed(&runner)
            );
            assert_eq!(
                jogger.stamina(),
                5.0,
                "({forward}, {right}): jogging drained"
            );
            assert!(
                (runner.stamina() - 4.0).abs() < 0.05,
                "({forward}, {right}): a second of sprint costs a second, got {}",
                runner.stamina()
            );
        }
    }

    #[test]
    fn backing_up_moves_at_the_backpedal_speed() {
        let mut sim = stamina_sim(0.0);

        hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

        assert!(
            (ground_speed(&sim) - 2.3).abs() < 0.1,
            "backing up is the 2.3 m/s backpedal speed, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn sprint_held_while_backing_up_walks_and_does_not_drain() {
        for (forward, right) in [(-1.0, 0.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let mut runner = clear_floor_sim(0.0);

            hold(&mut runner, &moving(forward, right, None, true), 60);

            assert!(
                (ground_speed(&runner) - 2.3).abs() < 0.1,
                "({forward}, {right}): the 2.3 m/s backpedal speed, got {}",
                ground_speed(&runner)
            );
            assert_eq!(
                runner.stamina(),
                5.0,
                "({forward}, {right}): stamina drained"
            );
        }
    }

    #[test]
    fn a_diagonal_covers_the_same_ground_as_a_straight_line_at_every_gait() {
        for (gait, straight, diagonal, sprint) in [
            ("walk", (-1.0, 0.0), (-1.0, 1.0), false),
            ("jog", (1.0, 0.0), (1.0, 1.0), false),
            ("sprint", (1.0, 0.0), (1.0, 1.0), true),
        ] {
            let mut along = clear_floor_sim(0.0);
            let mut across = clear_floor_sim(0.0);

            let straight_line = covered(
                &mut along,
                &moving(straight.0, straight.1, None, sprint),
                60,
            );
            let diagonal_line = covered(
                &mut across,
                &moving(diagonal.0, diagonal.1, None, sprint),
                60,
            );

            assert!(straight_line > 1.0, "{gait}: barely moved: {straight_line}");
            assert!(
                (straight_line - diagonal_line).abs() < 0.005 * straight_line,
                "{gait}: {diagonal_line} m diagonal vs {straight_line} m straight"
            );
        }
    }

    #[test]
    fn a_slowed_player_backs_up_slower_than_an_unloaded_walk() {
        let mut slowed = stamina_sim(25.0);
        let mut unloaded = stamina_sim(0.0);

        let slowed_distance = covered(&mut slowed, &moving(-1.0, 0.0, None, false), 60);
        let unloaded_distance = covered(&mut unloaded, &moving(-1.0, 0.0, None, false), 60);

        assert!(
            slowed_distance < unloaded_distance * 0.8,
            "{slowed_distance} m slowed vs {unloaded_distance} m unloaded"
        );
        assert!(
            (ground_speed(&slowed) - 1.61).abs() < 0.1,
            "0.7 of the 2.3 m/s backpedal speed, got {}",
            ground_speed(&slowed)
        );
    }

    #[test]
    fn a_held_lean_halves_the_backpedal_speed() {
        let mut sim = stamina_sim(0.0);

        hold(
            &mut sim,
            &moving(-1.0, 0.0, Some(LeanSide::Left), false),
            60,
        );

        assert!(
            (ground_speed(&sim) - 1.15).abs() < 0.1,
            "half of the 2.3 m/s backpedal speed, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn a_crouched_player_backs_up_at_half_the_backpedal_speed() {
        let mut sim = crouched_on(long_floor());

        hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

        assert!(
            (ground_speed(&sim) - 1.15).abs() < 0.1,
            "half of the 2.3 m/s backpedal speed, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn a_prone_player_backs_up_at_a_fifth_of_the_backpedal_speed() {
        let mut sim = prone_on(long_floor());

        hold(&mut sim, &moving(-1.0, 0.0, None, false), 60);

        assert!(
            (ground_speed(&sim) - 0.46).abs() < 0.05,
            "a fifth of the 2.3 m/s backpedal speed, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn sprint_held_forward_and_left_while_crouched_does_not_sprint_until_standing() {
        let mut sim = crouched_on(long_floor());

        hold(&mut sim, &moving(1.0, -1.0, None, true), 10);

        assert!(!sim.is_standing(), "still in the stand-up leg");
        assert_eq!(sim.stamina(), 5.0, "a sprint drained while not standing");
    }

    #[test]
    fn a_sprint_held_with_no_pool_strafes_at_the_slowed_jog_not_the_sprint() {
        let mut sim = stamina_sim(25.0);

        hold(&mut sim, &moving(0.0, 1.0, None, true), 60);

        assert_eq!(sim.stat(Stat::Stamina), 0.0, "the load emptied the pool");
        assert!(
            (ground_speed(&sim) - 2.8).abs() < 0.1,
            "0.7 of the 4 m/s jog, not of the 7 m/s sprint, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn a_forward_diagonal_sprint_that_runs_dry_drops_to_the_jog() {
        let mut config = test_config(rifle_with(5), vec![]);
        config.carry.player.recovery_per_second = 0.1;
        config.carry.player.restart_fraction = 0.5;
        let mut sim = SearchlightSim::new(long_floor(), Vec3::new(25.0, 0.0, 0.0), &[], config);

        hold(&mut sim, &moving(1.0, 1.0, None, true), 400);

        assert!(sim.stamina() < 0.5, "the sprint never ran dry");
        for _ in 0..10 {
            hold(&mut sim, &moving(1.0, 1.0, None, true), 1);
            assert!(
                (ground_speed(&sim) - 4.0).abs() < 0.1,
                "winded is the 4 m/s jog, not a walk or a stall, got {}",
                ground_speed(&sim)
            );
        }
    }

    #[test]
    fn no_sprint_load_keeps_the_slowed_speed() {
        let mut slowed_walker = stamina_sim(25.0);
        let mut slowed_runner = stamina_sim(25.0);
        let mut free_walker = stamina_sim(0.0);

        let walked = covered(&mut slowed_walker, &moving(1.0, 0.0, None, false), 60);
        let sprinted = covered(&mut slowed_runner, &moving(1.0, 0.0, None, true), 60);
        let free = covered(&mut free_walker, &moving(1.0, 0.0, None, false), 60);

        assert_eq!(slowed_runner.load_state(), LoadState::NoSprint);
        assert!(
            (sprinted - walked).abs() < 1e-3,
            "{sprinted} m sprinting vs {walked} m walking at 25 kg"
        );
        assert!(sprinted < free * 0.8, "{sprinted} m vs {free} m unloaded");
        assert!(
            (ground_speed(&slowed_runner) - 2.8).abs() < 0.1,
            "the slowed speed is 0.7 of the 4 m/s walk, got {}",
            ground_speed(&slowed_runner)
        );
        assert_eq!(
            slowed_runner.stamina(),
            0.0,
            "the load capped the pool at 0"
        );
        let stamina = explain(Stat::Stamina, &slowed_runner.stat_contributions());
        assert!(
            stamina.contains(&Contribution {
                source: SourceLabel::Load,
                stat: Stat::Stamina,
                verb: Verb::Cap(0.0),
            }),
            "{stamina:?}"
        );
    }

    #[test]
    fn sprint_while_leaning_keeps_lean_speed_and_stamina() {
        let mut walker = stamina_sim(0.0);
        let mut runner = stamina_sim(0.0);

        let walked = covered(
            &mut walker,
            &moving(1.0, 0.0, Some(LeanSide::Left), false),
            60,
        );
        let sprinted = covered(
            &mut runner,
            &moving(1.0, 0.0, Some(LeanSide::Left), true),
            60,
        );

        assert!(walked > 0.5, "a lean slows, it does not stop: {walked}");
        assert!(
            (sprinted - walked).abs() < 1e-3,
            "{sprinted} m sprinting vs {walked} m walking, both leaning"
        );
        assert!(
            (ground_speed(&runner) - 2.0).abs() < 0.1,
            "the lean speed is half the 4 m/s walk, got {}",
            ground_speed(&runner)
        );
        assert_eq!(runner.stamina(), 5.0, "a refused sprint drains nothing");
    }

    #[test]
    fn sprint_ends_when_stamina_runs_out_and_waits_for_the_restart_fraction() {
        let mut sim = stamina_sim_tuned(1.0, 0.5);
        let sprint = moving(1.0, 0.0, None, true);

        hold(&mut sim, &sprint, 330);
        let emptied_speed = ground_speed(&sim);
        let emptied_stamina = sim.stamina();
        hold(&mut sim, &sprint, 90);
        let under_restart_speed = ground_speed(&sim);
        let under_restart_stamina = sim.stamina();
        hold(&mut sim, &sprint, 60);
        let restarted_speed = ground_speed(&sim);

        assert!(
            (emptied_speed - 4.0).abs() < 0.1,
            "the pool ran dry after 5 s and the player walks, got {emptied_speed}"
        );
        assert!(
            emptied_stamina > 0.3 && emptied_stamina < 0.7,
            "stamina recovers while sprint is held and refused, got {emptied_stamina}"
        );
        assert!(
            (under_restart_speed - 4.0).abs() < 0.1,
            "at {under_restart_stamina} of a 5 s pool, under the 2.5 s restart, the player walks, \
             got {under_restart_speed}"
        );
        assert!(
            under_restart_stamina > 1.8 && under_restart_stamina < 2.2,
            "got {under_restart_stamina}"
        );
        assert!(
            restarted_speed > 6.0,
            "past the restart fraction the held key sprints again, got {restarted_speed}"
        );
    }

    #[test]
    fn a_released_sprint_key_stops_the_drain_and_recovers() {
        let mut sim = stamina_sim_tuned(2.0, 0.25);

        hold(&mut sim, &moving(1.0, 0.0, None, true), 120);
        let spent = sim.stamina();
        hold(&mut sim, &moving(1.0, 0.0, None, false), 30);

        assert!((spent - 3.0).abs() < 0.05, "two seconds of sprint: {spent}");
        assert!(
            (sim.stamina() - 4.0).abs() < 0.05,
            "half a second of walking recovers 2 s per second, got {}",
            sim.stamina()
        );
        assert!(
            (ground_speed(&sim) - 4.0).abs() < 0.1,
            "released, the player walks, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn gaining_no_sprint_load_mid_run_empties_stamina_and_stops_sprint() {
        let heavy_body = || {
            let mut config = loot_config(Remains {
                carried: vec![Item::Other(ItemId::new("loot"))],
                ..Remains::default()
            });
            config
                .carry
                .items
                .insert(ItemId::new("loot"), weighing(25.0));
            looting_sim(config)
        };
        let mut runner = heavy_body();
        let mut walker = heavy_body();
        let before = runner.stamina();
        runner.tick(&taking_the_first_item(), DT);
        walker.tick(&taking_the_first_item(), DT);

        runner.tick(&moving(1.0, 0.0, None, true), DT);
        let capped = runner.stamina();
        walker.tick(&moving(1.0, 0.0, None, false), DT);
        let sprinted = covered(&mut runner, &moving(1.0, 0.0, None, true), 60);
        let walked = covered(&mut walker, &moving(1.0, 0.0, None, false), 60);

        assert_eq!(before, 5.0, "stamina starts full");
        assert_eq!(runner.load_state(), LoadState::NoSprint);
        assert_eq!(capped, 0.0, "the pool cap clamps current on the next tick");
        assert!(walked > 1.0, "the walker barely moved: {walked}");
        assert!(
            (sprinted - walked).abs() < 1e-3,
            "{sprinted} m sprinting vs {walked} m walking at 25 kg"
        );
        assert!(
            (ground_speed(&runner) - 2.8).abs() < 0.1,
            "the slowed speed is 0.7 of the 4 m/s walk, got {}",
            ground_speed(&runner)
        );
    }

    #[test]
    fn sprint_stays_refused_while_the_lean_blends_back_and_starts_once_upright() {
        let mut sim = stamina_sim(0.0);
        hold(
            &mut sim,
            &moving(1.0, 0.0, Some(LeanSide::Right), false),
            30,
        );
        assert!(sim.player_lean().amount().abs() > 0.99, "the lean settled");
        let sprint = moving(1.0, 0.0, None, true);

        let mut blending_ticks = 0;
        let mut ticks = 0;
        while sim.player_lean().amount() != 0.0 && ticks < 60 {
            sim.tick(&sprint, DT);
            blending_ticks += 1;
            ticks += 1;
            if sim.player_lean().amount() != 0.0 {
                assert!(
                    ground_speed(&sim) < 4.1,
                    "tick {ticks}: sprinting while still leaned, at {} m/s",
                    ground_speed(&sim)
                );
            }
            assert_eq!(sim.stamina(), 5.0, "tick {ticks}: stamina drained leaned");
        }
        hold(&mut sim, &sprint, 30);

        assert!(blending_ticks > 3, "the lean took {blending_ticks} ticks");
        assert_eq!(sim.player_lean().amount(), 0.0);
        assert!(
            ground_speed(&sim) > 6.0,
            "upright again, the held key sprints, got {}",
            ground_speed(&sim)
        );
        assert!(sim.stamina() < 5.0);
    }

    #[test]
    fn sprinting_forward_holds_spread_at_the_capped_speed_ratio() {
        let mut sim = stamina_sim(0.0);
        let walk_spread = test_config(rifle_with(5), vec![]).accuracy.walk_spread;

        hold(&mut sim, &moving(1.0, 0.0, None, true), 60);

        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "the player is at sprint speed: {}",
            ground_speed(&sim)
        );
        let spread = sim.player_spread();
        assert!(spread.is_finite(), "{spread}");
        assert!(
            (spread - walk_spread * 1.5).abs() < 1e-6,
            "{spread} is not the spread at a 1.5 speed ratio"
        );
    }

    #[test]
    fn a_winded_latch_survives_releasing_and_pressing_sprint_again() {
        let mut sim = stamina_sim_tuned(1.0, 0.5);

        hold(&mut sim, &moving(1.0, 0.0, None, true), 305);
        hold(&mut sim, &moving(1.0, 0.0, None, false), 60);
        let released_stamina = sim.stamina();
        hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
        let repressed_speed = ground_speed(&sim);
        let repressed_stamina = sim.stamina();
        hold(&mut sim, &moving(1.0, 0.0, None, true), 90);
        let restarted_speed = ground_speed(&sim);

        assert!(
            released_stamina < 2.5,
            "still under the 2.5 s restart: {released_stamina}"
        );
        assert!(
            (repressed_speed - 4.0).abs() < 0.1,
            "at {repressed_stamina} the latch holds sprint back, got {repressed_speed}"
        );
        assert!(repressed_stamina < 2.5, "{repressed_stamina}");
        assert!(
            restarted_speed > 6.0,
            "past the restart fraction the key sprints, got {restarted_speed}"
        );
    }

    #[test]
    fn dropping_a_no_sprint_load_regrows_stamina_from_zero_and_waits_for_the_restart_fraction() {
        let mut config = loot_config(Remains {
            carried: vec![Item::Other(ItemId::new("loot"))],
            ..Remains::default()
        });
        config
            .carry
            .items
            .insert(ItemId::new("loot"), weighing(25.0));
        let mut sim = looting_sim(config);
        sim.tick(&taking_the_first_item(), DT);
        sim.tick(&idle(), DT);
        let loaded_stamina = sim.stamina();
        sim.tick(
            &asking(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::Body,
            }),
            DT,
        );
        sim.tick(&idle(), DT);
        let fine_again = sim.load_state();
        let sprint = moving(1.0, 0.0, None, true);

        let mut fastest_early: f32 = 0.0;
        let mut drained = false;
        for _ in 0..30 {
            let before = sim.stamina();
            sim.tick(&sprint, DT);
            drained |= sim.stamina() < before;
            fastest_early = fastest_early.max(ground_speed(&sim));
        }
        let early_speed = ground_speed(&sim);
        let early_stamina = sim.stamina();
        hold(&mut sim, &sprint, 60);
        let late_speed = ground_speed(&sim);

        assert_eq!(loaded_stamina, 0.0);
        assert!(!drained, "stamina drained: sprint began under the restart");
        assert!(
            fastest_early < 4.05,
            "sprint started before the restart fraction: {fastest_early} m/s"
        );
        assert_eq!(fine_again, LoadState::Fine);
        assert!(
            early_stamina > 0.3 && early_stamina < 0.7,
            "half a second of recovery from 0, not a full pool: {early_stamina}"
        );
        assert!(
            (early_speed - 4.0).abs() < 0.1,
            "under the 1.25 s restart the player walks, got {early_speed}"
        );
        assert!(
            late_speed > 6.0,
            "past the restart fraction the key sprints, got {late_speed}"
        );
    }

    #[test]
    fn sprint_held_with_no_move_input_neither_drains_nor_changes_the_gait() {
        let mut sim = stamina_sim(0.0);

        hold(&mut sim, &moving(0.0, 0.0, None, true), 60);
        let idle_stamina = sim.stamina();
        let idle_speed = ground_speed(&sim);
        hold(&mut sim, &moving(1.0, 0.0, None, false), 60);
        let walking_speed = ground_speed(&sim);

        assert_eq!(idle_stamina, 5.0);
        assert_eq!(idle_speed, 0.0);
        assert!((walking_speed - 4.0).abs() < 0.1, "{walking_speed}");
        assert_eq!(sim.stamina(), 5.0);
    }

    #[test]
    fn a_red_player_holding_sprint_and_forward_keeps_a_finite_zero_stamina() {
        let mut sim = load_sim(30.0);

        for _ in 0..120 {
            sim.tick(&moving(1.0, 0.0, None, true), DT);
            assert!(sim.stamina().is_finite(), "{}", sim.stamina());
            assert_eq!(sim.stamina(), 0.0);
        }

        assert_eq!(sim.stat(Stat::Stamina), 0.0);
        assert!(ground_speed(&sim) < 0.01, "{}", ground_speed(&sim));
    }

    #[test]
    fn a_red_player_has_zero_movement_speed_and_no_stamina() {
        let mut sim = load_sim(30.0);
        sim.tick(&idle(), DT);

        assert_eq!(sim.stat(Stat::MovementSpeed), 0.0);
        assert_eq!(sim.stat(Stat::Stamina), 0.0);
        let speed = movement_speed(&sim, SourceLabel::Load);
        assert_eq!(speed, [Verb::Cap(0.0)]);
        let stamina: Vec<Contribution> = explain(Stat::Stamina, &sim.stat_contributions());
        assert_eq!(stamina.len(), 1, "{stamina:?}");
    }

    /// A sim whose start rig adds 2 s to the stamina pool.
    fn stamina_rig_sim() -> SearchlightSim {
        let mut config = test_config(rifle_with(5), vec![]);
        config.carry.items.insert(
            ItemId::new("test_rig"),
            gear_def(
                searchlight_rules::ItemKind::Rig(crate::test_support::rig_spec(0)),
                vec![searchlight_rules::ItemStat {
                    stat: Stat::Stamina,
                    verb: Verb::Add(2.0),
                }],
            ),
        );
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    #[test]
    fn a_new_sim_starts_with_stamina_at_the_resolved_pool() {
        let sim = stamina_rig_sim();

        assert_eq!(sim.stat(Stat::Stamina), 7.0);
        assert_eq!(sim.stamina(), 7.0);
    }

    #[test]
    fn a_restarted_sim_starts_with_stamina_at_the_resolved_pool() {
        let mut sim = stamina_rig_sim();
        hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
        assert!(sim.stamina() < 7.0, "sprinting drained the pool");

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);

        assert_eq!(sim.stamina(), 7.0);
    }

    #[test]
    fn moving_items_off_the_player_below_slowed_restores_full_speed() {
        let heavy = |kg_a: f32, kg_b: f32| {
            let mut config = carrying(loot_config(Remains::default()), 0.0);
            config
                .carry
                .items
                .insert(ItemId::new("crate_a"), weighing(kg_a));
            config
                .carry
                .items
                .insert(ItemId::new("crate_b"), weighing(kg_b));
            config.loadout = config.loadout.with_inventory(vec![
                Item::Other(ItemId::new("crate_a")),
                Item::Other(ItemId::new("crate_b")),
            ]);
            looting_sim(config)
        };
        let walked_back = |sim: &mut SearchlightSim| {
            let start = sim.player().position;
            hold(sim, &backing_away(), 60);
            let end = sim.player().position;
            Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
        };
        let into_the_body = asking(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        });
        let mut lightened = heavy(15.0, 10.0);
        let mut still_loaded = heavy(15.0, 10.0);
        let mut unloaded = heavy(0.0, 0.0);

        lightened.tick(&into_the_body, DT);
        lightened.tick(&idle(), DT);
        still_loaded.tick(&idle(), DT);
        unloaded.tick(&idle(), DT);
        let state_before = still_loaded.load_state();
        let state_after = lightened.load_state();
        let after = walked_back(&mut lightened);
        let before = walked_back(&mut still_loaded);
        let free = walked_back(&mut unloaded);

        assert_eq!(state_before, LoadState::NoSprint);
        assert_eq!(state_after, LoadState::Fine);
        assert!(before < free * 0.8, "{before} m vs {free} m");
        assert!((after - free).abs() < 1e-3, "{after} m vs {free} m");
    }

    #[test]
    fn taking_a_heavy_item_from_a_body_slows_the_player() {
        let mut config = loot_config(Remains {
            carried: vec![Item::Other(ItemId::new("loot"))],
            ..Remains::default()
        });
        config
            .carry
            .items
            .insert(ItemId::new("loot"), weighing(20.0));
        let mut sim = looting_sim(config);
        sim.tick(&idle(), DT);
        let before = sim.load_state();

        sim.tick(&taking_the_first_item(), DT);
        sim.tick(&idle(), DT);

        assert_eq!(before, LoadState::Fine);
        assert_eq!(sim.load_kg(), 20.0);
        assert_eq!(sim.load_state(), LoadState::Slowed);
    }

    /// A magazine of the `body_mag` item holding `rounds` of `bullet`.
    fn body_mag(rounds: u32) -> Magazine {
        let spec = searchlight_rules::MagazineSpec {
            well: searchlight_rules::MagazineWell::new("test"),
            caliber: searchlight_rules::Caliber::new("test"),
            slot: searchlight_rules::SlotKind::new("test"),
            capacity: 30,
        };
        Magazine::filled(
            ItemId::new("body_mag"),
            &spec,
            &ItemId::new("bullet"),
            rounds,
        )
        .expect("the rounds fit the magazine")
    }

    /// Remains of 9.6 kg: a 0.5 kg backpack, a 4 kg `loot` item, 10 loose rounds of 0.02 kg
    /// (0.2), a 1 kg rig holding a 0.3 kg magazine of 10 rounds (1.5 in all) and a 3 kg rifle
    /// whose 0.3 kg magazine holds 5 rounds, one chambered (3.4 in all).
    fn weighed_remains_config() -> SimConfig {
        let mut rig = Rig::new(ItemId::new("body_rig"), &crate::test_support::rig_spec(1));
        rig.stow(body_mag(10)).expect("the rig has a slot");
        let mut config = loot_config(Remains {
            rig: Some(rig),
            backpack: Some(ItemId::new("backpack_small")),
            carried: vec![
                Item::Other(ItemId::new("loot")),
                crate::test_support::ammo_box("bullet", 10),
                Item::Weapon(crate::test_support::rifle_from(body_mag(5))),
            ],
        });
        let items = &mut config.carry.items;
        items.insert(ItemId::new("loot"), weighing(4.0));
        items.insert(ItemId::new("backpack_small"), weighing(0.5));
        items.insert(ItemId::new("bullet"), weighing(0.02));
        items.insert(ItemId::new("body_mag"), weighing(0.3));
        items.insert(ItemId::new("body_rig"), weighing(1.0));
        items.insert(ItemId::new("test_rifle"), weighing(3.0));
        config
    }

    #[test]
    fn looted_weight_is_the_remains_weight() {
        let mut sim = looting_sim(weighed_remains_config());
        sim.tick(&idle(), DT);
        let before = sim.looted_weight().expect("a body is open");
        let load_before = sim.load_kg();

        sim.tick(&taking_the_first_item(), DT);
        sim.tick(&idle(), DT);

        let after = sim.looted_weight().expect("the body is still open");
        assert!((before - 9.6).abs() < 1e-4, "{before} kg");
        assert!(
            (after - 5.6).abs() < 1e-4,
            "{after} kg after taking the 4 kg item"
        );
        assert!(
            (sim.load_kg() - load_before - 4.0).abs() < 1e-4,
            "the player's load rose by what the body lost"
        );
    }

    #[test]
    fn looted_weight_is_none_until_a_body_is_open() {
        let mut sim = sim_with_a_body(weighed_remains_config(), &[]);
        look_down_at_the_body(&mut sim);
        let unsearched = sim.looted_weight();

        let (done, _) = search(&mut sim, 30);

        assert!(done.is_some(), "the search never finished");
        assert_eq!(unsearched, None);
        assert!(sim.looted_weight().is_some());
    }

    #[test]
    fn a_dead_enemy_keeps_its_grade() {
        let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
        let mut sim = SearchlightSim::with_start(
            arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
            test_config(rifle_with(10), vec![]),
            Start::Empty,
        );
        sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
        sim.spawn_enemy(1, Grade::Novice).expect("a free marker");

        sim.kill_enemy(0);
        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
        assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
        assert_eq!(grade_of(1), Some(Some(Grade::Novice)));
    }

    #[test]
    fn a_dead_target_that_was_no_enemy_leaves_a_body_with_no_grade() {
        let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
        let mut sim = SearchlightSim::with_start(
            arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
            test_config(rifle_with(10), vec![]),
            Start::Empty,
        );
        sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
        sim.spawn_enemy(1, Grade::Veteran).expect("a free marker");
        sim.targets[sim.dummy_count + 1].enemy = None;

        sim.kill_enemy(0);
        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
        assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
        assert_eq!(grade_of(1), Some(None));
    }

    #[test]
    fn a_red_player_holding_a_lean_covers_no_ground_and_lists_both_scales() {
        let mut sim = load_sim(30.0);
        let start = sim.player().position;

        hold(&mut sim, &walking(Some(LeanSide::Left)), 60);

        let end = sim.player().position;
        let moved = Vec3::new(end.x - start.x, 0.0, end.z - start.z).length();
        assert!(moved < 0.01, "a red, leaning player moved {moved} m");
        assert_eq!(
            movement_speed(&sim, SourceLabel::Load),
            [Verb::Cap(0.0)],
            "the load cap is listed"
        );
        assert_eq!(
            movement_speed(&sim, SourceLabel::Stance),
            [Verb::Scale(0.5)],
            "the stance scale is listed"
        );
        assert_eq!(sim.stat(Stat::MovementSpeed), 0.0);
    }

    #[test]
    fn a_player_who_looted_a_heavy_item_restarts_at_the_start_kit_load() {
        let mut config = loot_config(Remains {
            carried: vec![Item::Other(ItemId::new("loot"))],
            ..Remains::default()
        });
        config
            .carry
            .items
            .insert(ItemId::new("loot"), weighing(20.0));
        let mut sim = looting_sim(config);
        sim.tick(&taking_the_first_item(), DT);
        sim.tick(&idle(), DT);
        let slowed = sim.load_state();

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);

        assert_eq!(slowed, LoadState::Slowed);
        assert_eq!(sim.load_kg(), 0.0);
        assert_eq!(sim.load_state(), LoadState::Fine);
        assert_eq!(movement_speed(&sim, SourceLabel::Load), []);
    }

    #[test]
    fn a_dead_enemy_leaves_a_body_at_its_floor_point() {
        let markers = [BODY_AT, Vec3::new(4.0, 0.0, 6.0)];
        let arena = arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 10.0)]);
        let config = loot_config(two_magazines());
        let mut sim = SearchlightSim::start(arena, config.clone());
        sim.tick(&idle(), DT);
        assert!(sim.bodies().is_empty(), "nothing has died yet");

        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let numbers: Vec<u16> = sim.bodies().keys().copied().collect();
        assert_eq!(numbers, [0, 1]);
        for (number, marker) in markers.iter().enumerate() {
            let body = &sim.bodies()[&u16::try_from(number).unwrap()];
            assert!(
                body.point.distance(*marker) < 0.05,
                "body {number} lies at {} not at {marker}",
                body.point
            );
            assert_eq!(body.remains, config.enemy_remains);
            assert!(!body.searched);
        }
    }

    #[test]
    fn a_finished_search_opens_the_bodys_two_magazines() {
        let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
        look_down_at_the_body(&mut sim);

        let (opened_on, feedback) = search(&mut sim, 30);

        let tick = opened_on.expect("the search never finished");
        let ticks = usize::try_from(SEARCH_TICKS).unwrap();
        assert!(
            (ticks - 1..=ticks + 1).contains(&tick),
            "the search finished on tick {tick}, not after about {ticks}"
        );
        assert!(feedback.contains(&Feedback::SearchOpened { body: 0 }));
        assert_eq!(sim.looting(), Some(0));
        let carried = &sim.bodies()[&0].remains.carried;
        assert_eq!(carried.len(), 2, "{carried:?}");
        assert!(
            carried
                .iter()
                .all(|item| matches!(item, Item::Magazine(m) if m.rounds() == 30)),
            "{carried:?}"
        );
        assert!(sim.bodies()[&0].searched);
    }

    #[test]
    fn use_on_a_living_enemy_starts_no_search() {
        let mut dead = sim_with_a_body(loot_config(two_magazines()), &[]);
        let mut living = loot_sim(loot_config(two_magazines()), &[]);
        look_down_at_the_body(&mut dead);
        look_down_at_the_body(&mut living);

        let (dead_opened, _) = search(&mut dead, 30);
        let (living_opened, feedback) = search(&mut living, 30);

        assert!(
            dead_opened.is_some(),
            "a dead enemy in the same place is searched"
        );
        assert_eq!(living_opened, None);
        assert!(
            !feedback.contains(&Feedback::SearchCancelled),
            "no search was started to cancel"
        );
        assert_eq!(living.looting(), None);
        assert_eq!(living.enemies_alive(), 1);
        assert!(living.bodies().is_empty());
    }

    #[test]
    fn leaving_reach_cancels_the_search() {
        let mut config = loot_config(two_magazines());
        config.search_ticks = 90;
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);
        assert_eq!(sim.body_in_view(), Some(0), "the body starts in view");

        let mut feedback = Vec::new();
        sim.tick(&using(), DT);
        feedback.extend(sim.drain_feedback());
        for _ in 0..60 {
            sim.tick(&backing_away(), DT);
            feedback.extend(sim.drain_feedback());
        }
        for _ in 0..100 {
            sim.tick(&idle(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let cancelled = feedback
            .iter()
            .filter(|feedback| **feedback == Feedback::SearchCancelled)
            .count();
        assert_eq!(cancelled, 1, "{feedback:?}");
        assert!(!opened(&feedback), "{feedback:?}");
        assert_eq!(sim.looting(), None);
    }

    #[test]
    fn using_a_searched_body_again_opens_it_the_same_tick() {
        let mut sim = looting_sim(loot_config(two_magazines()));
        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.drain_feedback();
        assert_eq!(sim.looting(), None);

        sim.tick(&using(), DT);

        assert_eq!(
            sim.drain_feedback(),
            [Feedback::SearchOpened { body: 0 }],
            "opened on the very tick of the press"
        );
        assert_eq!(sim.looting(), Some(0));
    }

    /// Where a second enemy stands, facing the player and out of the body's way.
    const KILLER_AT: Vec3 = Vec3::new(-6.0, 0.0, 6.0);

    /// A sim with a body at [`BODY_AT`] and a living enemy that shoots the player on sight
    /// after a long reaction, for `damage` a shot. Searches take `search_ticks`.
    fn sim_with_a_body_and_a_shooter(damage: u32, search_ticks: u32) -> SearchlightSim {
        let mut config = test_config(rifle_with(30), vec![]);
        config.enemy.patrol_speed = 0.0;
        config.enemy.reaction_ticks = 60;
        config.enemy.damage = damage;
        config.enemy_remains = two_magazines();
        config.search_ticks = search_ticks;
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[BODY_AT, KILLER_AT],
            &[Vec3::new(-3.0, 0.0, 3.0)],
        );
        let mut sim = SearchlightSim::start(arena, config);
        sim.tick(&idle(), DT);
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        sim
    }

    /// The index, counted from the sim's start, of the tick on which the shooter kills a player
    /// who does nothing.
    fn death_tick() -> usize {
        let mut sim = sim_with_a_body_and_a_shooter(100, SEARCH_TICKS);
        (0..300)
            .find(|_| {
                sim.tick(&idle(), DT);
                sim.drain_feedback().contains(&Feedback::PlayerDied)
            })
            .expect("the shooter never killed the player")
    }

    #[test]
    fn a_move_queued_on_the_tick_the_player_dies_is_not_applied() {
        let death = death_tick();
        let mut sim = sim_with_a_body_and_a_shooter(100, 2);
        look_down_at_the_body(&mut sim);
        let (opened_on, _) = search(&mut sim, 30);
        let elapsed = 1 + opened_on.expect("the search never finished") + 1;
        assert!(elapsed < death, "the screen opens after the death tick");
        for _ in elapsed..death {
            sim.tick(&idle(), DT);
        }
        assert_eq!(sim.looting(), Some(0), "the screen is still open");
        assert!(!sim.player_body().is_dead());
        sim.drain_feedback();

        sim.tick(&taking_the_first_item(), DT);

        assert!(sim.drain_feedback().contains(&Feedback::PlayerDied));
        assert_eq!(sim.loadout().inventory().len(), 0, "{:?}", sim.loadout());
        assert_eq!(sim.bodies()[&0].remains, two_magazines());
    }

    /// Presses use so a `search_ticks` search would finish on tick `finish` of a sim whose
    /// shooter does `damage` a shot, and returns each tick's feedback up to and including it.
    fn feedback_of_a_search_finishing_on(
        finish: usize,
        damage: u32,
        search_ticks: u32,
    ) -> Vec<Vec<Feedback>> {
        let mut sim = sim_with_a_body_and_a_shooter(damage, search_ticks);
        look_down_at_the_body(&mut sim);
        let press = finish - usize::try_from(search_ticks).unwrap();
        (1..=finish)
            .map(|tick| {
                let command = if tick == press { using() } else { idle() };
                sim.tick(&command, DT);
                sim.drain_feedback()
            })
            .collect()
    }

    #[test]
    fn a_search_finishing_on_the_tick_the_player_dies_opens_nothing() {
        let death = death_tick();
        let ticks = 20;
        // The same schedule against a shooter that cannot kill finishes the search on `death`.
        let control = feedback_of_a_search_finishing_on(death, 1, ticks);
        let last = control.last().expect("the schedule has ticks");
        assert!(opened(last), "the schedule misses the finish: {control:?}");

        let lethal = feedback_of_a_search_finishing_on(death, 100, ticks);

        let last = lethal.last().expect("the schedule has ticks");
        assert!(last.contains(&Feedback::PlayerDied), "{lethal:?}");
        assert!(!opened(last), "{lethal:?}");
        assert!(
            !last.contains(&Feedback::SearchCancelled),
            "death ends the search without a word: {lethal:?}"
        );
    }

    #[test]
    fn restart_removes_bodies_and_restores_the_kit_and_inventory() {
        let mut config = loot_config(two_magazines());
        config.loadout = config
            .loadout
            .clone()
            .with_backpack(ItemId::new("backpack_small"))
            .with_inventory(vec![rag()]);
        let start = config.loadout.clone();
        let mut sim = looting_sim(config);
        sim.tick(&taking_the_first_item(), DT);
        assert_eq!(sim.loadout().inventory().len(), 2, "a magazine was taken");

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);

        assert!(sim.bodies().is_empty(), "{:?}", sim.bodies());
        assert_eq!(sim.looting(), None);
        assert_eq!(sim.loadout(), &start);
        assert_eq!(sim.enemies_alive(), 1, "the enemy stands again");
    }

    #[test]
    fn a_move_from_the_body_being_looted_applies_on_the_tick() {
        let mut sim = looting_sim(loot_config(two_magazines()));

        sim.tick(&taking_the_first_item(), DT);

        assert_eq!(sim.loadout().inventory().len(), 1);
        assert!(matches!(sim.loadout().inventory()[0], Item::Magazine(_)));
        assert_eq!(sim.bodies()[&0].remains.carried.len(), 1);
    }

    #[test]
    fn a_move_from_a_body_not_being_looted_is_refused() {
        let mut config = loot_config(two_magazines());
        config.loadout = config.loadout.clone().with_inventory(vec![rag()]);
        let mut sim = sim_with_a_body(config, &[]);
        assert!(sim.bodies().contains_key(&0), "the enemy left a body");
        let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

        sim.tick(&taking_the_first_item(), DT);
        sim.tick(
            &asking(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::Body,
            }),
            DT,
        );

        assert_eq!(sim.loadout(), &loadout);
        assert_eq!(sim.bodies()[&0], body);
    }

    #[test]
    fn a_move_from_a_body_out_of_reach_is_refused() {
        let mut sim = looting_sim(loot_config(two_magazines()));
        for _ in 0..90 {
            sim.tick(&backing_away(), DT);
        }
        let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

        sim.tick(&taking_the_first_item(), DT);

        assert_eq!(sim.loadout(), &loadout);
        assert_eq!(sim.bodies()[&0], body);
    }

    #[test]
    fn looted_out_of_reach_is_true_only_while_a_body_screen_is_open_beyond_reach() {
        let mut in_reach = looting_sim(loot_config(two_magazines()));
        let mut closed = looting_sim(loot_config(two_magazines()));
        let mut beyond = looting_sim(loot_config(two_magazines()));
        let before_any_search = sim_with_a_body(loot_config(two_magazines()), &[]);
        in_reach.tick(&idle(), DT);
        closed.tick(&asking(InventoryCommand::Close), DT);
        for _ in 0..90 {
            closed.tick(&backing_away(), DT);
            beyond.tick(&backing_away(), DT);
        }

        assert_eq!(beyond.looting(), Some(0), "the screen stays open");
        assert_eq!(closed.looting(), None);
        assert!(!in_reach.looted_out_of_reach(), "open and in reach");
        assert!(!before_any_search.looted_out_of_reach(), "no screen yet");
        assert!(!closed.looted_out_of_reach(), "closed, then out of reach");
        assert!(beyond.looted_out_of_reach(), "open and out of reach");
    }

    #[test]
    fn close_ends_the_looting() {
        let mut sim = looting_sim(loot_config(two_magazines()));
        let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.tick(&taking_the_first_item(), DT);

        assert_eq!(sim.looting(), None);
        assert_eq!(sim.loadout(), &loadout, "a closed screen moves nothing");
        assert_eq!(sim.bodies()[&0], body);
    }

    #[test]
    fn a_body_behind_a_wall_is_not_in_view() {
        let wall = (Vec3::new(-3.0, 0.0, 0.7), Vec3::new(3.0, 4.0, 0.8));
        let mut open = sim_with_a_body(loot_config(two_magazines()), &[]);
        let mut walled = sim_with_a_body(loot_config(two_magazines()), &[wall]);
        look_down_at_the_body(&mut open);
        look_down_at_the_body(&mut walled);

        let (opened_behind_the_wall, _) = search(&mut walled, 30);

        assert_eq!(open.body_in_view(), Some(0));
        assert_eq!(walled.body_in_view(), None);
        assert_eq!(opened_behind_the_wall, None);
        assert_eq!(walled.looting(), None);
    }

    #[test]
    fn a_control_in_reach_keeps_the_use_over_a_body_in_view() {
        // The body lies 1 m ahead; the ray, 40 degrees down, passes 0.6 m from its point and
        // reaches the post 0.1 m after its closest approach, so the post does not hide the body
        // by being nearer: only the control's priority keeps the search from starting.
        let near = Vec3::new(0.0, 0.0, 1.0);
        let post = (Vec3::new(-0.3, 0.0, 1.45), Vec3::new(0.3, 1.0, 1.9));
        let route = [Vec3::new(0.0, 0.0, 10.0)];
        let pitch = -40.0_f32.to_radians();
        let with_post = arena_with_controls(&[], Vec3::ZERO, &[near], &route, &[post]);
        let mut mode = ArenaMode::new(with_post, loot_config(two_magazines()), wave_tuning(1));
        mode.sim_mut().kill_enemy(0);
        mode.tick(&idle(), DT);
        mode.tick(&turning(0.0, pitch), DT);
        assert_eq!(
            mode.sim().body_in_view(),
            Some(0),
            "the post does not hide the body"
        );
        assert_eq!(mode.sim().control_in_reach(), Some(0));
        assert_eq!(mode.tally().map(|tally| tally.wave), Some(1));

        mode.tick(&using(), DT);
        let mut feedback = mode.drain_feedback();
        for _ in 0..20 {
            mode.tick(&idle(), DT);
            feedback.extend(mode.drain_feedback());
        }

        assert_eq!(
            mode.tally().map(|tally| tally.wave),
            Some(2),
            "the control's action fired"
        );
        assert!(!opened(&feedback), "{feedback:?}");
        assert_eq!(mode.sim().looting(), None);
    }

    #[test]
    fn a_body_in_line_but_beyond_search_reach_is_not_in_view() {
        let mut short = loot_config(two_magazines());
        short.search_reach = 1.0;
        let mut near = sim_with_a_body(loot_config(two_magazines()), &[]);
        let mut far = sim_with_a_body(short, &[]);
        look_down_at_the_body(&mut near);
        look_down_at_the_body(&mut far);

        let (opened_far, _) = search(&mut far, 30);

        assert_eq!(
            near.body_in_view(),
            Some(0),
            "dead on the ray and within the default reach"
        );
        assert_eq!(far.body_in_view(), None);
        assert_eq!(opened_far, None);
        assert_eq!(far.looting(), None);
    }

    #[test]
    fn a_body_looked_at_just_short_of_its_point_is_in_view() {
        let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
        let pitch = sim.eye_height().atan2(BODY_AT.z - 0.3);

        sim.tick(&turning(0.0, -pitch), DT);
        sim.drain_feedback();
        let (opened_on, _) = search(&mut sim, 30);

        assert_eq!(
            sim.body_in_view(),
            Some(0),
            "the floor ahead of it is not a wall"
        );
        assert!(opened_on.is_some(), "the search never finished");
    }

    #[test]
    fn a_search_opens_exactly_search_ticks_after_the_press() {
        for ticks in [1_u32, 2, 6, 10] {
            let mut config = loot_config(two_magazines());
            config.search_ticks = ticks;
            let mut sim = sim_with_a_body(config, &[]);
            look_down_at_the_body(&mut sim);

            let (opened_on, _) = search(&mut sim, 30);

            assert_eq!(
                opened_on,
                Some(usize::try_from(ticks).unwrap()),
                "{ticks} ticks"
            );
        }
    }

    /// A sim looking at a body whose search takes `ticks`.
    fn sim_to_search_for(ticks: u32) -> SearchlightSim {
        let mut config = loot_config(two_magazines());
        config.search_ticks = ticks;
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);
        sim
    }

    #[test]
    fn search_progress_counts_from_the_press() {
        let mut sim = sim_to_search_for(10);
        assert_eq!(sim.search_progress(), None, "no search before the press");

        sim.tick(&using(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress {
                elapsed: 0,
                total: 10
            })
        );

        for elapsed in 1..=3 {
            sim.tick(&idle(), DT);
            assert_eq!(
                sim.search_progress(),
                Some(SearchProgress { elapsed, total: 10 })
            );
        }
    }

    #[test]
    fn changing_search_ticks_mid_search_keeps_the_started_total() {
        let mut sim = sim_to_search_for(10);
        sim.tick(&using(), DT);
        sim.tick(&idle(), DT);

        sim.origin.1.search_ticks = 40;
        sim.tick(&idle(), DT);

        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress {
                elapsed: 2,
                total: 10
            })
        );
    }

    #[test]
    fn a_one_tick_search_shows_progress_after_the_press_and_opens_the_next_tick() {
        let mut sim = sim_to_search_for(1);

        sim.tick(&using(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress {
                elapsed: 0,
                total: 1
            })
        );
        assert_eq!(sim.looting(), None);

        sim.tick(&idle(), DT);

        assert_eq!(sim.search_progress(), None);
        assert_eq!(sim.looting(), Some(0));
    }

    #[test]
    fn pressing_use_again_mid_search_does_not_reset_the_progress() {
        let mut sim = sim_to_search_for(10);
        sim.tick(&using(), DT);
        sim.tick(&idle(), DT);
        sim.tick(&idle(), DT);

        sim.tick(&using(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress {
                elapsed: 3,
                total: 10
            })
        );

        sim.tick(&idle(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress {
                elapsed: 4,
                total: 10
            })
        );
    }

    #[test]
    fn a_cancelled_search_has_no_progress() {
        let mut sim = sim_to_search_for(90);
        sim.tick(&using(), DT);
        assert!(sim.search_progress().is_some());

        for _ in 0..60 {
            sim.tick(&backing_away(), DT);
        }

        assert_eq!(sim.search_progress(), None);
    }

    #[test]
    fn reopening_a_searched_body_has_no_progress() {
        let mut sim = looting_sim(loot_config(two_magazines()));
        sim.tick(&asking(InventoryCommand::Close), DT);

        sim.tick(&using(), DT);

        assert_eq!(sim.looting(), Some(0));
        assert_eq!(sim.search_progress(), None);
    }

    #[test]
    fn an_inventory_move_applies_with_no_body_being_looted() {
        let mut config = test_config(rifle_with(30), vec![]);
        config.loadout = Loadout::new(rifle_with(30), empty_rig(2))
            .with_inventory(vec![rag(), Item::Magazine(mag(30, 30))]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        sim.tick(
            &asking(InventoryCommand::Move {
                from: Source::Inventory(1),
                to: Place::MagazineSlots,
            }),
            DT,
        );

        assert_eq!(sim.rig().slots(), [Some(mag(30, 30)), None]);
        assert_eq!(sim.loadout().inventory(), [rag()]);
    }

    #[test]
    fn a_dying_player_ends_the_looting_and_moves_nothing() {
        let mut sim = looting_sim(loot_config(two_magazines()));
        let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&taking_the_first_item(), DT);

        assert_eq!(sim.looting(), None);
        assert!(sim.player_body().is_dead(), "no restart was asked for");
        assert_eq!(sim.loadout(), &loadout);
        assert_eq!(sim.bodies()[&0], body);
    }

    mod waves {
        use super::*;
        use crate::test_support::arena_with;

        /// The test tuning with the eye 0.715 m above the centre, where the standing volumes
        /// were posed to be shot level.
        fn config() -> SimConfig {
            let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
            crate::test_support::set_eye_above_centre(&mut config, 0.715);
            config
        }

        fn idle() -> SearchlightCommand {
            SearchlightCommand::default()
        }

        fn pull() -> SearchlightCommand {
            SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            }
        }

        fn restart() -> SearchlightCommand {
            SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            }
        }

        /// A far waypoint straight ahead of the markers, so enemies face away from the player.
        const AHEAD: Vec3 = Vec3::new(0.0, 0.0, 40.0);

        fn empty_sim(markers: &[Vec3]) -> SearchlightSim {
            SearchlightSim::with_start(
                arena_with(&[], Vec3::ZERO, markers, &[AHEAD]),
                config(),
                Start::Empty,
            )
        }

        fn hits(feedback: Vec<Feedback>) -> Vec<u16> {
            feedback
                .into_iter()
                .filter_map(|feedback| match feedback {
                    Feedback::Hit { target, .. } => Some(target),
                    _ => None,
                })
                .collect()
        }

        #[test]
        fn spawn_enemy_places_an_enemy_at_the_marker() {
            let mut sim = empty_sim(&[Vec3::new(5.0, 0.0, 10.0), Vec3::new(-5.0, 0.0, 10.0)]);
            assert_eq!(sim.enemy_count(), 0);

            let spawned = sim.spawn_enemy(1, Grade::Experienced);

            assert_eq!(spawned, Ok(()));
            assert_eq!(sim.enemy_count(), 1);
            assert_eq!(sim.enemies_alive(), 1);
            let state = sim.enemy_state(0).expect("the enemy spawned");
            assert!((state.position.x + 5.0).abs() < 1e-3, "{state:?}");
            assert!((state.position.z - 10.0).abs() < 1e-3, "{state:?}");
            assert!((state.position.y - STAND_HEIGHT).abs() < 1e-3, "{state:?}");
        }

        #[test]
        fn a_spawned_enemy_faces_its_nearest_waypoint_and_walks_it() {
            let arena = arena_with(
                &[],
                Vec3::new(0.0, 0.0, -10.0),
                &[Vec3::new(0.0, 0.0, 10.0)],
                &[Vec3::new(10.0, 0.0, 10.0), AHEAD],
            );
            let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");

            let spawned = sim.enemy_state(0).expect("the enemy spawned");
            for _ in 0..30 {
                sim.tick(&idle(), DT);
            }

            let walked = sim.enemy_state(0).expect("the enemy is alive");
            assert!((spawned.yaw - FRAC_PI_2).abs() < 1e-3, "{spawned:?}");
            assert!(walked.position.x > 0.5, "{walked:?}");
        }

        #[test]
        fn a_spawned_enemy_takes_the_next_target_number_after_the_dummies() {
            let mut arena =
                (*arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD])).clone();
            arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0), Vec3::new(-4.0, 0.0, 4.0)];
            let mut sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");

            let feedback = run_until_hit(&mut sim, &pull());

            assert_eq!(hits(feedback), [2]);
        }

        #[test]
        fn a_respawned_enemy_takes_a_new_target_number_and_the_dead_keep_theirs() {
            let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");
            sim.kill_enemy(0);
            sim.tick(&idle(), DT);
            assert_eq!(sim.enemies_alive(), 0);
            sim.drain_feedback();

            let respawned = sim.spawn_enemy(0, Grade::Experienced);
            let feedback = run_until_hit(&mut sim, &pull());

            assert_eq!(respawned, Ok(()));
            assert_eq!(sim.enemy_count(), 2);
            assert!(sim.enemy_state(0).is_none());
            assert!(sim.enemy_state(1).is_some());
            assert_eq!(hits(feedback), [1]);
        }

        #[test]
        fn an_occupied_marker_is_not_free() {
            let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 20.0)]);
            let before = sim.free_enemy_spawns();

            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");
            let while_occupied = sim.free_enemy_spawns();
            sim.kill_enemy(0);
            sim.tick(&idle(), DT);
            let after_death = sim.free_enemy_spawns();

            assert_eq!(before, [0, 1]);
            assert_eq!(while_occupied, [1]);
            assert_eq!(after_death, [0, 1]);
        }

        #[test]
        fn a_marker_within_a_capsule_width_of_a_character_is_not_free() {
            let mut arena = (*arena_with(
                &[],
                Vec3::ZERO,
                &[
                    Vec3::new(0.55, 0.0, 0.0),
                    Vec3::new(0.9, 0.0, 0.0),
                    Vec3::new(-8.0, 0.0, 4.0),
                    Vec3::new(-8.5, 0.0, 4.0),
                    Vec3::new(-8.0, 5.0, 4.0),
                ],
                &[AHEAD],
            ))
            .clone();
            arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0)];
            let sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);

            let free = sim.free_enemy_spawns();

            // 0.55 m from the player and 0.0 and 0.5 m from the dummy are touching; 0.9 m is not,
            // and a marker high above the dummy still counts as on it.
            assert_eq!(free, [1]);
        }

        #[test]
        fn spawn_enemy_refuses_an_occupied_or_unknown_marker() {
            let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);

            let unknown = sim.spawn_enemy(1, Grade::Experienced);
            let first = sim.spawn_enemy(0, Grade::Experienced);
            let occupied = sim.spawn_enemy(0, Grade::Experienced);

            assert_eq!(unknown, Err(SpawnError::UnknownMarker { marker: 1 }));
            assert_eq!(first, Ok(()));
            assert_eq!(occupied, Err(SpawnError::OccupiedMarker { marker: 0 }));
            assert_eq!(sim.enemy_count(), 1);
        }

        #[test]
        fn with_start_at_markers_matches_start() {
            let arena = arena_with(
                &[],
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
                &[AHEAD],
            );

            let with = SearchlightSim::with_start(arena.clone(), config(), Start::AtMarkers);
            let plain = SearchlightSim::start(arena, config());

            assert_eq!(with.enemy_count(), 2);
            assert_eq!(with.enemies_alive(), 2);
            assert_eq!(with.enemy_state(1), plain.enemy_state(1));
            assert_eq!(with.free_enemy_spawns(), plain.free_enemy_spawns());
            assert_eq!(with.kills(), 0);
        }

        #[test]
        fn kills_counts_player_kills_and_resets_on_restart() {
            let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
            sim.spawn_enemy(0, Grade::Experienced).expect("free");
            sim.spawn_enemy(1, Grade::Experienced).expect("free");
            let none = sim.kills();

            sim.kill_enemy(0);
            let one = sim.kills();
            sim.kill_enemy(1);
            let two = sim.kills();
            sim.tick(&idle(), DT);
            let after_removal = sim.kills();
            sim.kill_player();
            sim.tick(&restart(), DT);

            assert_eq!((none, one, two, after_removal), (0, 1, 2, 2));
            assert_eq!(sim.kills(), 0);
            assert_eq!(sim.enemy_count(), 0);
            assert_eq!(sim.enemies_alive(), 0);
        }

        #[test]
        fn an_empty_start_survives_restart() {
            let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
            sim.spawn_enemy(0, Grade::Experienced).expect("free");
            sim.kill_player();

            sim.tick(&restart(), DT);

            assert!(!sim.player_body().is_dead());
            assert_eq!(sim.enemy_count(), 0);
            assert_eq!(sim.free_enemy_spawns(), [0, 1]);
            assert_eq!(sim.spawn_enemy(0, Grade::Experienced), Ok(()));
            assert_eq!(sim.enemy_count(), 1);
        }

        #[test]
        fn a_restart_of_an_at_markers_sim_brings_the_enemies_back() {
            let arena = arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD]);
            let mut sim = SearchlightSim::with_start(arena, config(), Start::AtMarkers);
            sim.kill_enemy(0);
            sim.tick(&idle(), DT);
            assert_eq!(sim.enemies_alive(), 0);
            sim.kill_player();

            sim.tick(&restart(), DT);

            assert_eq!(sim.enemies_alive(), 1);
            assert_eq!(sim.kills(), 0);
        }

        #[test]
        fn a_hit_on_a_dummy_is_not_a_kill() {
            let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
            arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 10.0)];
            let mut config = config();
            set_round_damage(&mut config, 1_000);
            let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::AtMarkers);

            let feedback = run_until_hit(&mut sim, &pull());

            assert_eq!(hits(feedback), [0]);
            assert!(sim.dummy_body(0).expect("a dummy").is_dead());
            assert_eq!(sim.kills(), 0);
        }

        #[test]
        fn a_non_lethal_hit_on_an_enemy_is_not_a_kill_and_the_lethal_one_is() {
            let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
            sim.spawn_enemy(0, Grade::Experienced).expect("free");
            // The 3-tick cooldown allows the second pull on tick 3; each round lands the tick
            // after its pull, and two 30-damage head hits kill.
            let mut kills_after = Vec::new();
            for tick in 0..5 {
                sim.tick(
                    &if tick == 0 || tick == 3 {
                        pull()
                    } else {
                        idle()
                    },
                    DT,
                );
                kills_after.push(sim.kills());
                if tick == 0 {
                    assert!(!sim.enemy_body(0).expect("an enemy").is_dead());
                    assert_eq!(sim.enemies_alive(), 1);
                }
            }

            assert_eq!(kills_after, [0, 0, 0, 0, 1]);
            assert_eq!(sim.enemies_alive(), 0);
            assert_eq!(sim.enemy_count(), 1);
        }

        #[test]
        fn a_dead_enemy_is_counted_once_however_long_it_lies() {
            let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
            sim.spawn_enemy(0, Grade::Experienced).expect("free");

            sim.kill_enemy(0);
            for _ in 0..5 {
                sim.tick(&idle(), DT);
            }

            assert_eq!(sim.kills(), 1);
        }
    }

    fn gear_def(
        kind: searchlight_rules::ItemKind,
        stats: Vec<searchlight_rules::ItemStat>,
    ) -> searchlight_rules::ItemDef {
        searchlight_rules::ItemDef {
            class: searchlight_rules::ItemClass::Gear,
            kind,
            stats,
            ..crate::test_support::weighing(0.0)
        }
    }

    fn capacity_stat(verb: Verb) -> Vec<searchlight_rules::ItemStat> {
        vec![searchlight_rules::ItemStat {
            stat: Stat::CarryCapacity,
            verb,
        }]
    }

    fn rig_def(slots: u32, capacity: Option<Verb>) -> searchlight_rules::ItemDef {
        gear_def(
            searchlight_rules::ItemKind::Rig(crate::test_support::rig_spec(slots)),
            capacity.map(capacity_stat).unwrap_or_default(),
        )
    }

    fn pack_def(capacity: Option<Verb>) -> searchlight_rules::ItemDef {
        gear_def(
            searchlight_rules::ItemKind::Backpack(searchlight_rules::BackpackSpec {}),
            capacity.map(capacity_stat).unwrap_or_default(),
        )
    }

    fn wearing(from: usize) -> SearchlightCommand {
        asking(InventoryCommand::Wear { from })
    }

    fn slotting_inventory_item(index: usize) -> SearchlightCommand {
        asking(InventoryCommand::Move {
            from: Source::Inventory(index),
            to: Place::MagazineSlots,
        })
    }

    /// `config` with `inventory` carried, and definitions for the gear the wear tests name: the
    /// 5-slot `rig_five`, and the backpacks `pack_big` and `pack_frame`.
    fn with_gear_to_wear(mut config: SimConfig, inventory: Vec<Item>) -> SimConfig {
        let items = &mut config.carry.items;
        items.insert(ItemId::new("rig_five"), rig_def(5, None));
        items.insert(ItemId::new("pack_big"), pack_def(None));
        items.insert(ItemId::new("pack_frame"), pack_def(Some(Verb::Scale(1.2))));
        items.insert(ItemId::new("test_rig"), rig_def(1, None));
        config.loadout = config.loadout.with_inventory(inventory);
        config
    }

    fn sim_wearing(spares: Vec<Magazine>, inventory: Vec<Item>) -> SearchlightSim {
        let config = with_gear_to_wear(test_config(rifle_with(10), spares), inventory);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn rig_item(id: &str) -> Item {
        Item::Rig(ItemId::new(id))
    }

    #[test]
    fn a_dead_enemys_remains_follow_its_grade() {
        let veteran_remains = Remains {
            rig: Some(Rig::new(
                ItemId::new("rig_five"),
                &crate::test_support::rig_spec(5),
            )),
            ..Remains::default()
        };
        let default_remains = Remains {
            rig: Some(Rig::new(
                ItemId::new("test_rig"),
                &crate::test_support::rig_spec(3),
            )),
            ..Remains::default()
        };
        let mut config = test_config(rifle_with(10), vec![]);
        config.enemy_remains = default_remains.clone();
        config
            .grade_remains
            .insert(Grade::Veteran, veteran_remains.clone());
        let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
        let mut sim = SearchlightSim::with_start(
            arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
            config,
            Start::Empty,
        );
        sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
        sim.spawn_enemy(1, Grade::Rookie).expect("a free marker");

        sim.kill_enemy(0);
        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let remains_of = |number: u16| sim.bodies().get(&number).map(|body| body.remains.clone());
        assert_eq!(remains_of(0), Some(veteran_remains), "the veteran's body");
        assert_eq!(remains_of(1), Some(default_remains), "the rookie's body");
    }

    #[test]
    fn reload_right_after_a_rig_swap_does_not_start() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
        let mut script = vec![wearing(0), reload(), pull()];
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[1], [], "no reload begins on an empty rig");
        assert_eq!(ticks[2], [Feedback::Fired], "the pull is not blocked");
        assert!(ticks[3..].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
        assert_eq!(sim.rig().slots(), [None, None, None, None, None]);
        assert_eq!(
            sim.loadout().inventory(),
            [rig_item("test_rig"), Item::Magazine(mag(30, 30))],
            "the full magazine is still in the inventory"
        );
    }

    #[test]
    fn reload_after_slotting_a_magazine_in_the_new_rig_takes_it() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
        let mut script = vec![wearing(0), slotting_inventory_item(1), reload()];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        assert!(ticks[..12].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[12], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(
            sim.rig().slots(),
            [None, None, None, None, None],
            "the slot the new magazine left stays free"
        );
        assert_eq!(
            sim.loadout().inventory(),
            [rig_item("test_rig"), Item::Magazine(mag(30, 9))],
            "the spent magazine went to the end of the inventory"
        );
    }

    #[test]
    fn wearing_a_rig_mid_reload_ends_it_and_the_rifle_keeps_its_magazine() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
        let mut script = vec![reload(), idle(), wearing(0), pull()];
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks[3],
            [Feedback::Fired],
            "the reload stopped, so the pull fires"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 8)),
            "the rifle's own magazine, one round chambered and one spent"
        );
        assert_eq!(sim.rig().slots(), [None, None, None, None, None]);
        assert_eq!(
            sim.loadout().inventory(),
            [rig_item("test_rig"), Item::Magazine(mag(30, 30))]
        );
    }

    #[test]
    fn wearing_a_backpack_mid_reload_lets_it_finish() {
        let mut sim = sim_wearing(
            vec![mag(30, 30)],
            vec![Item::Other(ItemId::new("pack_big"))],
        );
        let mut script = vec![reload(), idle(), wearing(0)];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert!(ticks[..10].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(
            sim.loadout().inventory().last(),
            Some(&Item::Magazine(mag(30, 9)))
        );
        assert_eq!(sim.loadout().backpack(), Some(&ItemId::new("pack_big")));
    }

    #[test]
    fn a_reload_pressed_on_the_tick_of_a_rig_wear_does_not_happen() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
        let rifle_before = sim.rifle().clone();
        let reload_and_wear = SearchlightCommand {
            reload: true,
            inventory: Some(InventoryCommand::Wear { from: 0 }),
            ..SearchlightCommand::default()
        };
        let mut script = vec![reload_and_wear];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert!(ticks.iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(sim.rifle(), &rifle_before);
        assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
        assert_eq!(
            sim.loadout().inventory(),
            [rig_item("test_rig"), Item::Magazine(mag(30, 30))]
        );
    }

    #[test]
    fn a_wear_on_the_tick_the_player_dies_is_not_applied() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
        let loadout = sim.loadout().clone();

        sim.kill_player();
        sim.tick(&wearing(0), DT);
        sim.tick(&wearing(0), DT);

        assert!(sim.player_body().is_dead());
        assert_eq!(sim.loadout(), &loadout);
        assert_eq!(sim.rig().item(), &ItemId::new("test_rig"));
    }

    #[test]
    fn a_rig_wear_does_not_cut_a_shot_cooldown() {
        let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);

        let ticks = run(&mut sim, &[pull(), wearing(0), pull(), pull()]);

        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[2], [], "the 3-tick cooldown is still running");
        assert_eq!(ticks[3], [Feedback::Fired], "and ends on its own tick");
        assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
    }

    #[test]
    fn a_refused_wear_mid_reload_changes_nothing_and_the_reload_finishes() {
        let inventory = || vec![Item::Other(ItemId::new("bandage")), rig_item("rig_five")];
        for from in [0, 5] {
            let mut control = sim_wearing(vec![mag(30, 30)], inventory());
            let mut sim = sim_wearing(vec![mag(30, 30)], inventory());
            let mut wear_script = vec![reload(), idle(), wearing(from)];
            wear_script.extend([idle(); 8]);
            let mut control_script = vec![reload(), idle(), idle()];
            control_script.extend([idle(); 8]);

            let ticks = run(&mut sim, &wear_script);
            run(&mut control, &control_script);

            assert!(ticks[..10].iter().all(Vec::is_empty), "{from}: {ticks:?}");
            assert_eq!(ticks[10], [Feedback::ReloadDone], "{from}");
            assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "{from}");
            assert_eq!(sim.loadout(), control.loadout(), "{from}");
            let mut expected = inventory();
            expected.push(Item::Magazine(mag(30, 9)));
            assert_eq!(sim.loadout().inventory(), expected, "{from}");
        }
    }

    #[test]
    fn a_wear_while_looting_is_ignored() {
        let config = with_gear_to_wear(
            loot_config(two_magazines()),
            vec![rig_item("rig_five"), Item::Other(ItemId::new("pack_big"))],
        );
        let mut sim = looting_sim(config);
        let before = sim.loadout().clone();

        sim.tick(&wearing(0), DT);
        sim.tick(&wearing(1), DT);

        assert_eq!(sim.looting(), Some(0), "the loot screen stays open");
        assert_eq!(sim.loadout(), &before);

        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.tick(&wearing(0), DT);

        assert_eq!(sim.looting(), None);
        assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
        assert_eq!(sim.loadout().inventory()[0], rig_item("test_rig"));
    }

    #[test]
    fn a_wear_while_searching_is_ignored() {
        let config = with_gear_to_wear(loot_config(two_magazines()), vec![rig_item("rig_five")]);
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);
        sim.tick(&using(), DT);
        assert_eq!(sim.searching(), Some(0), "the search has begun");
        let before = sim.loadout().clone();

        sim.tick(&wearing(0), DT);

        assert_eq!(sim.searching(), Some(0), "the search goes on");
        assert_eq!(sim.loadout(), &before);
    }

    #[test]
    fn a_backpack_swap_changes_resolved_capacity_on_the_next_tick() {
        let mut config = with_gear_to_wear(
            test_config(rifle_with(10), vec![]),
            vec![Item::Other(ItemId::new("pack_big"))],
        );
        config.carry.items.insert(
            ItemId::new("backpack_small"),
            pack_def(Some(Verb::Add(10.0))),
        );
        config
            .carry
            .items
            .insert(ItemId::new("pack_big"), pack_def(Some(Verb::Add(15.0))));
        config.loadout = config.loadout.with_backpack(ItemId::new("backpack_small"));
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        assert_eq!(sim.carry_sheet().capacity, 40.0);

        sim.tick(&wearing(0), DT);
        let on_the_wear_tick = sim.carry_sheet().capacity;
        sim.tick(&idle(), DT);

        assert_eq!(on_the_wear_tick, 45.0);
        assert_eq!(sim.carry_sheet().capacity, 45.0);
        assert_eq!(sim.stat(Stat::CarryCapacity), 45.0);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Other(ItemId::new("backpack_small"))]
        );
    }

    #[test]
    fn a_rig_swap_changes_resolved_capacity_through_the_rigs_stats() {
        let mut config = with_gear_to_wear(
            test_config(rifle_with(10), vec![]),
            vec![rig_item("rig_five")],
        );
        config
            .carry
            .items
            .insert(ItemId::new("test_rig"), rig_def(0, Some(Verb::Add(2.0))));
        config
            .carry
            .items
            .insert(ItemId::new("rig_five"), rig_def(5, Some(Verb::Add(5.0))));
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        assert_eq!(sim.carry_sheet().capacity, 32.0);

        sim.tick(&wearing(0), DT);

        assert_eq!(sim.carry_sheet().capacity, 35.0);
    }

    fn held_model() -> Arc<moho_level::Model> {
        let path = crate::assets_root().join(crate::body::PLAYER_BODY);
        Arc::new(moho_level::load_model(&path).expect("the placeholder player body loads"))
    }

    fn held_sim() -> (SearchlightSim, Arc<moho_level::Model>) {
        let model = held_model();
        let sim = arena_sim(rifle_with(5), vec![]).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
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
        let model = held_model();
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = 2.0;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );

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

    /// The shipped paces: a jog of 6.0 m/s and a sprint of 8.0, on a floor long enough to run along.
    fn paced_config() -> SimConfig {
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = crate::tuning::SHIPPED_JOG_SPEED;
        config.sprint_speed = crate::tuning::SHIPPED_SPRINT_SPEED;
        config.backpedal_speed = crate::tuning::SHIPPED_BACKPEDAL_SPEED;
        config
    }

    fn paced_sim_with(model: Arc<moho_level::Model>) -> SearchlightSim {
        let gaits = crate::test_support::measured_gaits(&model);
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], paced_config())
            .with_player_body(model, gaits)
    }

    fn paced_sim() -> (SearchlightSim, Arc<moho_level::Model>) {
        let model = held_model();
        (paced_sim_with(Arc::clone(&model)), model)
    }

    fn sprint_forward() -> SearchlightCommand {
        SearchlightCommand {
            sprint: true,
            ..walk_forward()
        }
    }

    fn base_rate(sim: &SearchlightSim) -> f32 {
        sim.player_animator()
            .expect("the sim has a player body")
            .base()
            .speed()
    }

    /// Asserts the player moves at `speed` m/s on the ground, so a clip checked next belongs to it.
    fn assert_moving_at(sim: &SearchlightSim, speed: f32) {
        let now = ground_speed(sim);
        assert!(
            (now - speed).abs() < 0.05,
            "the player moves at {now} m/s, not {speed}"
        );
    }

    /// Asserts the body plays `clip` at the rate that matches the player's speed to the clip's
    /// measured stride.
    fn assert_plays_at_its_stride_rate(
        sim: &SearchlightSim,
        model: &moho_level::Model,
        clip: &str,
    ) {
        let stride = crate::body::stride_speed(model, clip)
            .unwrap_or_else(|| panic!("the placeholder body strides {clip}"));
        let wanted = ground_speed(sim) / stride;
        assert_eq!(base_clip(sim, model), clip);
        assert!(
            (base_rate(sim) - wanted).abs() < 0.01,
            "{clip} plays at {}, the speed over its stride is {wanted}",
            base_rate(sim)
        );
    }

    #[test]
    fn jogging_plays_rifle_jog_and_sprinting_rifle_run_each_at_its_stride_rate() {
        let (mut sim, model) = paced_sim();

        hold(&mut sim, &walk_forward(), 150);

        assert_moving_at(&sim, 6.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_jog");
        assert!((base_rate(&sim) - 1.0).abs() < 0.1, "{}", base_rate(&sim));

        hold(&mut sim, &sprint_forward(), 150);

        assert_moving_at(&sim, 8.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_run");
        assert!((base_rate(&sim) - 1.0).abs() < 0.1, "{}", base_rate(&sim));
    }

    #[test]
    fn leaning_mid_jog_drops_the_legs_to_the_slower_jog_clip() {
        let (mut sim, model) = paced_sim();
        hold(&mut sim, &walk_forward(), 150);
        assert_moving_at(&sim, 6.0);
        assert_eq!(base_clip(&sim, &model), "rifle_jog");

        hold(&mut sim, &walking(Some(LeanSide::Left)), 240);

        assert_moving_at(&sim, 3.0);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_jog_slow");
    }

    #[test]
    fn backing_up_at_the_backpedal_pace_plays_the_walk_at_its_stride_rate() {
        let (mut sim, model) = paced_sim();
        let backwards = SearchlightCommand {
            movement: CharacterCommand {
                forward: -1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        hold(&mut sim, &backwards, 150);

        assert_moving_at(&sim, crate::tuning::SHIPPED_BACKPEDAL_SPEED);
        assert_plays_at_its_stride_rate(&sim, &model, "rifle_walk");
    }

    #[test]
    fn a_body_without_gait_clips_scales_the_walk_to_the_stretch_limit() {
        let model = Arc::new(crate::test_support::model_without_clip(
            crate::body::PLAYER_BODY,
            &["rifle_jog_slow", "rifle_jog", "rifle_run"],
        ));
        let mut sim = paced_sim_with(Arc::clone(&model));

        hold(&mut sim, &walk_forward(), 150);

        assert_moving_at(&sim, 6.0);
        assert_eq!(base_clip(&sim, &model), "rifle_walk");
        assert!(
            (base_rate(&sim) - 1.6).abs() < 1e-3,
            "the walk plays at {}, not the 1.6 stretch limit",
            base_rate(&sim)
        );
    }

    #[test]
    fn crossing_the_jog_edge_past_the_margin_and_back_inside_it_switches_clip_once() {
        let (mut sim, model) = paced_sim();
        let stride = |clip| crate::body::stride_speed(&model, clip).expect("a measured clip");
        let edge = (stride("rifle_jog_slow") * stride("rifle_jog")).sqrt();
        let margin = crate::tuning::SHIPPED_HELD_BODY.band_margin;
        let at = |speed: f32| SearchlightCommand {
            movement: CharacterCommand {
                forward: speed / crate::tuning::SHIPPED_JOG_SPEED,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &at(edge - 0.8), 120);
        assert_moving_at(&sim, edge - 0.8);
        assert_eq!(base_clip(&sim, &model), "rifle_jog_slow");
        let mut clips = vec![base_clip(&sim, &model)];
        let mut slowest_inside = f32::MAX;

        for (speed, ticks) in [(edge + margin + 0.25, 120), (edge + 0.02, 120)] {
            for _ in 0..ticks {
                sim.tick(&at(speed), DT);
                clips.push(base_clip(&sim, &model));
                if speed < edge + 0.1 {
                    slowest_inside = slowest_inside.min(ground_speed(&sim));
                }
            }
        }

        assert!(
            slowest_inside > edge - margin,
            "the speed fell to {slowest_inside}, out of the margin of {edge}"
        );
        assert_moving_at(&sim, edge + 0.02);
        clips.dedup();
        assert_eq!(clips, ["rifle_jog_slow", "rifle_jog"]);
    }

    #[test]
    fn each_character_plays_its_own_stride_table() {
        let player_model = held_model();
        let enemy_model = Arc::new(crate::test_support::model_with_clip_stretched(
            crate::body::BODY,
            "rifle_walk",
            1.9 / 1.5,
        ));
        let mut config = test_config(rifle_with(5), vec![]);
        config.move_settings.max_speed = 2.0;
        config.enemy.patrol_speed = 1.0;
        config.enemy.sight_range = 0.5;
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -20.0),
            &[Vec3::new(3.0, 0.0, 4.0)],
            &[Vec3::new(13.0, 0.0, 4.0)],
        );
        let mut sim = SearchlightSim::start(arena, config)
            .with_player_body(
                Arc::clone(&player_model),
                crate::test_support::measured_gaits(&player_model),
            )
            .with_enemy_body(
                Arc::clone(&enemy_model),
                crate::test_support::measured_gaits(&enemy_model),
            );

        hold(&mut sim, &walk_forward(), 120);

        let player_stride = crate::body::stride_speed(&player_model, "rifle_walk").expect("walk");
        let enemy_stride = crate::body::stride_speed(&enemy_model, "rifle_walk").expect("walk");
        assert!(
            (player_stride - enemy_stride).abs() > 0.3,
            "the bodies stride alike: {player_stride}, {enemy_stride}"
        );
        let enemy = sim.enemy_state(0).expect("the enemy lives").velocity;
        let enemy_speed = Vec2::new(enemy.x, enemy.z).length();
        assert!((enemy_speed - 2.0).abs() < 0.05, "{enemy_speed}");
        assert_moving_at(&sim, 2.0);
        let player_rate = base_rate(&sim);
        let enemy_rate = sim.enemy_animator(0).expect("an enemy body").base().speed();
        assert!(
            (player_rate - ground_speed(&sim) / player_stride).abs() < 0.01,
            "the player plays at {player_rate}, its stride calls for {}",
            ground_speed(&sim) / player_stride
        );
        assert!(
            (enemy_rate - enemy_speed / enemy_stride).abs() < 0.01,
            "the enemy plays at {enemy_rate}, its stride calls for {}",
            enemy_speed / enemy_stride
        );
    }

    #[test]
    fn two_sims_with_the_same_inputs_match_clip_and_rate_every_tick() {
        let (mut first, model) = paced_sim();
        let (mut second, _) = paced_sim();
        let script: Vec<SearchlightCommand> = (0..420)
            .map(|tick| match tick / 60 {
                0 => idle(),
                1 | 2 => walk_forward(),
                3 | 4 => walking(Some(LeanSide::Right)),
                5 => sprint_forward(),
                _ => idle(),
            })
            .collect();
        let mut clips = std::collections::BTreeSet::new();
        let mut rates = Vec::new();

        for (tick, command) in script.iter().enumerate() {
            first.tick(command, DT);
            second.tick(command, DT);

            let (clip, rate) = (base_clip(&first, &model), base_rate(&first));
            assert_eq!(clip, base_clip(&second, &model), "tick {tick}");
            assert_eq!(rate, base_rate(&second), "tick {tick}");
            clips.insert(clip);
            rates.push(rate);
        }

        assert!(
            clips.len() >= 4,
            "the run should show idle, a jog, a slower jog and a run: {clips:?}"
        );
        assert!(
            rates.iter().any(|rate| (rate - 1.0).abs() > 0.05),
            "the rate never left 1"
        );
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

    use crate::test_support::{LOAD_TICKS, ammo_box, with_round_defs};

    const L: usize = LOAD_TICKS as usize;

    fn loading(magazine: Source, from: usize) -> SearchlightCommand {
        asking(InventoryCommand::Load { magazine, from })
    }

    /// A sim on a flat floor knowing the test rounds, carrying `inventory`.
    fn loading_sim(rifle: Firearm, spares: Vec<Magazine>, inventory: Vec<Item>) -> SearchlightSim {
        let mut config = with_round_defs(test_config(rifle, spares));
        config.loadout = config.loadout.with_inventory(inventory);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn idle_for(sim: &mut SearchlightSim, ticks: usize) {
        run(sim, &vec![idle(); ticks]);
    }

    fn magazine_at(sim: &SearchlightSim, index: usize) -> &Magazine {
        match &sim.loadout().inventory()[index] {
            Item::Magazine(magazine) => magazine,
            other => panic!("expected a magazine at {index}, got {other:?}"),
        }
    }

    /// The rounds in the box at inventory `index`, or `None` when it holds no box.
    fn boxed_in(sim: &SearchlightSim, index: usize) -> Option<u32> {
        match sim.loadout().inventory().get(index) {
            Some(Item::AmmoBox(held)) => Some(held.count()),
            _ => None,
        }
    }

    fn bandage() -> Item {
        Item::Other(ItemId::new("bandage"))
    }

    #[test]
    fn loading_from_a_box_of_ten_takes_ten_load_steps_and_the_box_is_gone() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
        );

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, 10 * L - 1);
        let before_the_last = (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1));
        idle_for(&mut sim, 1);

        assert_eq!(
            before_the_last,
            (9, Some(1)),
            "nine steps in, one round left"
        );
        assert_eq!(magazine_at(&sim, 0).rounds(), 10);
        assert_eq!(sim.loadout().inventory().len(), 1, "the empty box is gone");
        idle_for(&mut sim, 3 * L);
        assert_eq!(magazine_at(&sim, 0).rounds(), 10, "the load has ended");
    }

    #[test]
    fn one_round_loads_every_load_ticks() {
        for load_ticks in [1_u32, 5] {
            let ticks = load_ticks as usize;
            let mut config = with_round_defs(test_config(rifle_with(10), vec![]));
            config.load_ticks = load_ticks;
            config.loadout = config
                .loadout
                .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

            sim.tick(&loading(Source::Inventory(0), 1), DT);
            idle_for(&mut sim, ticks - 1);
            let early = magazine_at(&sim, 0).rounds();
            idle_for(&mut sim, 1);
            let first = magazine_at(&sim, 0).rounds();
            idle_for(&mut sim, ticks);
            let second = magazine_at(&sim, 0).rounds();

            assert_eq!(
                (early, first, second),
                (0, 1, 2),
                "{load_ticks} ticks a round"
            );
        }
    }

    #[test]
    fn at_1500_ms_four_rounds_take_six_seconds() {
        // 1500 ms a round is 90 ticks at 60 Hz, so four rounds are 360 ticks.
        let slow = |command: SearchlightCommand| SearchlightCommand {
            load_ticks: Some(90),
            ..command
        };
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
        );

        sim.tick(&slow(loading(Source::Inventory(0), 1)), DT);
        for _ in 0..359 {
            sim.tick(&slow(idle()), DT);
        }
        let just_before = magazine_at(&sim, 0).rounds();
        sim.tick(&slow(idle()), DT);
        let at_six_seconds = magazine_at(&sim, 0).rounds();
        for _ in 0..89 {
            sim.tick(&slow(idle()), DT);
        }
        let before_the_fifth = magazine_at(&sim, 0).rounds();
        sim.tick(&slow(idle()), DT);

        assert_eq!(just_before, 3, "three rounds in just short of six seconds");
        assert_eq!(at_six_seconds, 4, "the fourth round at six seconds");
        assert_eq!(before_the_fifth, 4);
        assert_eq!(magazine_at(&sim, 0).rounds(), 5);
    }

    /// The rounds in the magazine after a load started under `start_ticks` has run `after` more
    /// ticks, each under `ticks_at(index)` from index 1.
    fn rounds_after(
        start_ticks: Option<u32>,
        after: usize,
        ticks_at: impl Fn(usize) -> Option<u32>,
    ) -> u32 {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
        );
        sim.tick(
            &SearchlightCommand {
                load_ticks: start_ticks,
                ..loading(Source::Inventory(0), 1)
            },
            DT,
        );
        for index in 1..=after {
            let command = SearchlightCommand {
                load_ticks: ticks_at(index),
                ..idle()
            };
            sim.tick(&command, DT);
        }
        magazine_at(&sim, 0).rounds()
    }

    #[test]
    fn a_load_time_changed_mid_load_leaves_the_round_in_flight_and_times_the_next() {
        // The load starts under 90 ticks; every tick after it carries 30.
        let slow_then_quick = |_index: usize| Some(30);

        let checkpoints =
            [89, 90, 119, 120, 150].map(|idle| rounds_after(Some(90), idle, slow_then_quick));

        assert_eq!(
            checkpoints,
            [0, 1, 1, 2, 3],
            "the first round lands on its 90-tick schedule, then 30 ticks a round"
        );
    }

    #[test]
    fn the_longest_and_shortest_load_times_set_the_pace() {
        let at = |ticks: u32, idle: usize| rounds_after(Some(ticks), idle, |_| Some(ticks));

        assert_eq!([at(120, 239), at(120, 240)], [1, 2], "2000 ms a round");
        assert_eq!([at(15, 59), at(15, 60)], [3, 4], "250 ms a round");
    }

    #[test]
    fn a_command_carrying_no_load_ticks_loads_at_the_configs_pace() {
        let at = |idle: usize| rounds_after(None, idle, |_| None);

        assert_eq!([at(L - 1), at(L)], [0, 1]);
    }

    #[test]
    fn closing_the_screen_after_four_load_steps_keeps_four_loaded_and_six_boxed() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
        );

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, 4 * L);
        sim.tick(&asking(InventoryCommand::Close), DT);
        idle_for(&mut sim, 3 * L);

        assert_eq!(magazine_at(&sim, 0).rounds(), 4);
        assert_eq!(boxed_in(&sim, 1), Some(6));
    }

    #[test]
    fn five_ball_then_five_ap_loaded_fire_ap_first() {
        let mut sim = loading_sim(
            rifle_with(0),
            vec![mag(30, 0)],
            vec![ammo_box("test_round", 5), ammo_box("test_round_ap", 5)],
        );

        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        idle_for(&mut sim, 5 * L);
        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        idle_for(&mut sim, 5 * L);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 12);

        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "both boxes were emptied, and the reload stowed the rifle's spent magazine"
        );
        let mut chambered = Vec::new();
        let mut fired = 0;
        for _ in 0..10 {
            chambered.push(sim.rifle().chamber().cloned());
            let ticks = run(&mut sim, &[pull(), idle(), idle()]);
            fired += fired_on(&ticks).len();
        }
        let ball = Some(ItemId::new("test_round"));
        let ap = Some(ItemId::new("test_round_ap"));
        assert_eq!(fired, 10);
        assert_eq!(
            chambered[..5],
            [ap.clone(), ap.clone(), ap.clone(), ap.clone(), ap]
        );
        assert_eq!(
            chambered[5..],
            [ball.clone(), ball.clone(), ball.clone(), ball.clone(), ball]
        );
        assert_eq!(sim.rifle().chamber(), None);
    }

    #[test]
    fn a_ball_and_an_ap_hit_report_each_profiles_damage() {
        for (round, damage) in [("test_round", 30), ("test_round_ap", 55)] {
            let mut config = with_round_defs(test_config(rifle_with(0), vec![mag(30, 0)]));
            config.loadout = config.loadout.with_inventory(vec![ammo_box(round, 3)]);
            let mut sim = dummy_ahead(10.0, BodyPart::Torso, config);
            sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
            idle_for(&mut sim, 3 * L);
            sim.tick(&reload(), DT);
            idle_for(&mut sim, 12);
            sim.drain_feedback();

            let ticks = fire_and_wait(&mut sim, pull_without_gravity(), 60);

            let damages: Vec<u32> = ticks
                .iter()
                .flatten()
                .filter_map(|feedback| match feedback {
                    Feedback::Hit { report, .. } => Some(report.damage),
                    _ => None,
                })
                .collect();
            assert_eq!(damages, [damage], "a hit by {round}");
        }
    }

    #[test]
    fn a_move_while_loading_ends_the_load_then_moves() {
        // Each command leaves the indices the load holds valid, so only ending the load stops it.
        let cases = [
            (
                "a move",
                bandage(),
                asking(InventoryCommand::Move {
                    from: Source::Inventory(2),
                    to: Place::Inventory,
                }),
                bandage(),
            ),
            (
                "a wear",
                rig_item("rig_five"),
                wearing(2),
                rig_item("test_rig"),
            ),
        ];
        for (label, last, command, last_after) in cases {
            let config = with_round_defs(with_gear_to_wear(
                test_config(rifle_with(10), vec![]),
                vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10), last],
            ));
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

            sim.tick(&loading(Source::Inventory(0), 1), DT);
            idle_for(&mut sim, L);
            sim.tick(&command, DT);
            idle_for(&mut sim, 3 * L);

            assert_eq!(
                sim.loadout().inventory(),
                [
                    Item::Magazine(mag(30, 1)),
                    ammo_box("test_round", 9),
                    last_after
                ],
                "{label} ends the load after the one round that went in, and still applies"
            );
        }
    }

    #[test]
    fn a_second_load_while_loading_ends_the_first() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![
                Item::Magazine(mag(30, 0)),
                Item::Magazine(mag(30, 0)),
                ammo_box("test_round", 20),
            ],
        );

        sim.tick(&loading(Source::Inventory(0), 2), DT);
        idle_for(&mut sim, L);
        sim.tick(&loading(Source::Inventory(1), 2), DT);
        idle_for(&mut sim, 3 * L);

        assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the first stopped");
        assert_eq!(magazine_at(&sim, 1).rounds(), 3, "the second loads on");
        assert_eq!(boxed_in(&sim, 2), Some(16));
    }

    #[test]
    fn a_load_while_looting_is_refused() {
        let mut config = with_round_defs(loot_config(two_magazines()));
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = looting_sim(config);
        let before = sim.loadout().clone();

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, 2 * L);
        let while_looting = sim.loadout().clone();
        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, 2 * L);

        assert_eq!(while_looting, before, "nothing loads on the loot screen");
        assert_eq!(sim.looting(), None);
        assert_eq!(magazine_at(&sim, 0).rounds(), 2, "the gear screen loads");
        assert_eq!(boxed_in(&sim, 1), Some(8));
    }

    #[test]
    fn a_load_while_searching_is_refused() {
        let mut config = with_round_defs(loot_config(two_magazines()));
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);
        sim.tick(&using(), DT);
        assert_eq!(sim.searching(), Some(0), "the search has begun");
        let before = sim.loadout().clone();

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);

        assert_eq!(sim.searching(), Some(0), "the search goes on");
        assert_eq!(sim.loadout(), &before);
    }

    #[test]
    fn a_refused_load_changes_nothing_and_starts_no_load() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![
                Item::Magazine(mag(30, 0)),
                ammo_box("test_round_other", 5),
                ammo_box("test_round", 10),
            ],
        );
        let before = sim.loadout().clone();

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, 2 * L);
        let after_the_refusal = sim.loadout().clone();
        sim.tick(&loading(Source::Inventory(0), 2), DT);
        idle_for(&mut sim, 2 * L);

        assert_eq!(after_the_refusal, before, "another caliber loads nothing");
        assert_eq!(
            magazine_at(&sim, 0).rounds(),
            2,
            "a load of the right caliber goes on"
        );
        assert_eq!(boxed_in(&sim, 1), Some(5));
        assert_eq!(boxed_in(&sim, 2), Some(8));
    }

    #[test]
    fn a_load_from_a_box_of_another_caliber_loads_nothing_and_ends() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round_other", 5)],
        );
        let before = sim.loadout().clone();

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        let ended = sim.loading();
        idle_for(&mut sim, 2 * L);

        assert_eq!(ended, None, "the first step refused and ended the load");
        assert_eq!(sim.loading(), None);
        assert_eq!(sim.loadout(), &before);
    }

    #[test]
    fn a_reload_that_swaps_the_loading_slot_magazine_ends_the_load() {
        let mut sim = loading_sim(
            rifle_with(5),
            vec![mag(30, 0)],
            vec![ammo_box("test_round", 10)],
        );

        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 6 * L);

        let loaded = sim.rifle().magazine().unwrap().rounds();
        assert_eq!(
            sim.rig().slots(),
            [None],
            "the magazine being loaded went into the rifle, leaving its slot free"
        );
        assert_eq!(
            sim.loadout().inventory().last(),
            Some(&Item::Magazine(mag(30, 4))),
            "the rifle's old magazine went to the inventory and was not loaded into"
        );
        assert_eq!(sim.loading(), None, "the reload ended the load");
        assert_eq!(
            boxed_in(&sim, 0),
            Some(10 - loaded),
            "every round that left the box is in the magazine the reload put in the rifle"
        );
        assert!(loaded >= 1, "some rounds went in before the swap");
    }

    #[test]
    fn a_reload_from_slot_one_ends_a_load_on_slot_one() {
        use crate::test_support::foreign_mag;

        // Slot 0 holds a magazine the rifle cannot take, so the reload takes slot 1.
        let mut sim = loading_sim(
            rifle_with(5),
            vec![foreign_mag(30, 0), mag(30, 0)],
            vec![ammo_box("test_round", 10)],
        );

        sim.tick(&loading(Source::MagazineSlot(1), 0), DT);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 6 * L);

        let loaded = sim.rifle().magazine().unwrap().rounds();
        assert_eq!(sim.loading(), None);
        assert_eq!(
            sim.rig().slots(),
            [Some(foreign_mag(30, 0)), None],
            "the magazine from slot 1 went into the rifle, leaving the slot free"
        );
        assert_eq!(
            sim.loadout().inventory().last(),
            Some(&Item::Magazine(mag(30, 4))),
            "the old rifle magazine went to the inventory and was not loaded into"
        );
        assert_eq!(boxed_in(&sim, 0), Some(10 - loaded));
    }

    #[test]
    fn a_reload_from_slot_one_leaves_a_load_on_slot_zero_going() {
        use crate::test_support::foreign_mag;

        let mut sim = loading_sim(
            rifle_with(5),
            vec![foreign_mag(30, 0), mag(30, 0)],
            vec![ammo_box("test_round", 10)],
        );

        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 6 * L);

        assert_eq!(sim.loading(), Some(Source::MagazineSlot(0)));
        assert_eq!(
            sim.rig().slots(),
            [Some(foreign_mag(30, 6)), None],
            "slot 0 kept loading through the reload from slot 1"
        );
        assert_eq!(
            sim.loadout().inventory().last(),
            Some(&Item::Magazine(mag(30, 4)))
        );
        assert_eq!(boxed_in(&sim, 0), Some(4));
    }

    #[test]
    fn death_ends_a_load_and_a_restart_does_not_resume_it() {
        let mut sim = loading_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
        );
        let start = sim.loadout().clone();
        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the load was under way");

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);
        idle_for(&mut sim, 3 * L);

        assert_eq!(sim.loadout(), &start, "the restart kit is not loaded into");
    }

    /// A sim on open ground whose rig holds `spares` and whose inventory holds `inventory`, with
    /// the given reload and charge times.
    fn hand_reload_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        inventory: Vec<Item>,
        times: (u32, u32),
    ) -> SearchlightSim {
        let mut config = test_config(rifle, spares);
        config.remove_ticks = times.0 / 2;
        config.seat_ticks = times.0 - times.0 / 2;
        config.charge_ticks = times.1;
        config.loadout = config.loadout.with_inventory(inventory);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn hand_reloading(from: Source) -> SearchlightCommand {
        asking(InventoryCommand::HandReload { from })
    }

    #[test]
    fn a_hand_reload_seats_the_inventory_magazine_after_the_normal_time() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![rag(), Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(1))];
        script.extend([idle(); 10]);

        let started = run(&mut sim, &script[..1]);
        let held = (
            sim.loadout().staged().cloned(),
            sim.rifle().magazine().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let removed = run(&mut sim, &script[1..6]);
        let between = (
            sim.loadout().staged().cloned(),
            sim.rifle().magazine().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &script[6..]);

        assert_eq!(started, [vec![]]);
        assert_eq!(held.0, Some(mag(30, 30)), "the magazine is in hand");
        assert_eq!(
            held.1,
            Some(mag(30, 9)),
            "the rifle keeps its own through the remove"
        );
        assert_eq!(held.2, [rag()]);
        assert!(removed.iter().all(Vec::is_empty), "{removed:?}");
        assert_eq!(between.0, Some(mag(30, 30)), "the magazine stays in hand");
        assert_eq!(
            between.1, None,
            "the rifle has no magazine between remove and seat"
        );
        assert_eq!(
            between.2,
            [rag(), Item::Magazine(mag(30, 9))],
            "the old magazine was stowed at the end of the remove"
        );
        assert!(rest[..4].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[4], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [rag(), Item::Magazine(mag(30, 9))]
        );
    }

    #[test]
    fn the_rifle_cannot_fire_during_a_hand_reload_of_an_empty_chamber() {
        let mut sim = hand_reload_sim(
            rifle_with(0),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([pull(); 13]);
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert!(fired_on(&ticks).is_empty(), "{ticks:?}");
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "{ticks:?}"
        );
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
    }

    #[test]
    fn a_pull_during_a_chambered_hand_reload_stops_it_fires_and_returns_the_magazine() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([pull(); 9]);
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [1, 4, 7]);
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 30))]);
        assert_eq!(sim_rounds(&sim), (true, 6));
    }

    #[test]
    fn a_hand_reload_on_an_empty_chamber_adds_the_charge_time() {
        let mut sim = hand_reload_sim(
            rifle_with(0),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..14], vec![vec![]; 14][..], "{ticks:?}");
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim_rounds(&sim), (true, 29));
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the empty magazine was stowed"
        );
    }

    #[test]
    fn a_hand_reload_during_a_reload_is_refused() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![
            reload(),
            idle(),
            idle(),
            hand_reloading(Source::Inventory(0)),
        ];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        let done: Vec<usize> = ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(done, [10], "{ticks:?}");
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 20)),
            "the key reload's"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 9))],
            "the refused magazine never left the inventory"
        );
    }

    #[test]
    fn a_key_reload_during_a_hand_reload_is_refused() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0)), idle(), reload()];
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        let done: Vec<usize> = ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(done, [10], "{ticks:?}");
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 30)),
            "the hand reload's"
        );
        assert_eq!(
            sim.rig().slots(),
            [Some(mag(30, 20))],
            "the rig is untouched"
        );
    }

    #[test]
    fn a_hand_reload_of_something_that_does_not_fit_starts_no_reload() {
        use crate::test_support::foreign_mag;

        let refused = [
            (vec![rag()], Source::Inventory(0)),
            (
                vec![Item::Magazine(foreign_mag(30, 30))],
                Source::Inventory(0),
            ),
            (vec![Item::Magazine(mag(30, 30))], Source::Inventory(1)),
            (vec![Item::Magazine(mag(30, 30))], Source::MagazineSlot(0)),
            (vec![Item::Magazine(mag(30, 30))], Source::BodyCarried(0)),
        ];
        for (inventory, from) in refused {
            let mut sim = hand_reload_sim(
                rifle_with(10),
                vec![mag(30, 20)],
                inventory.clone(),
                (10, 4),
            );
            let before = sim.loadout().clone();

            let ticks = run(&mut sim, &[hand_reloading(from), pull()]);

            assert_eq!(ticks[1], [Feedback::Fired], "{inventory:?} from {from:?}");
            assert_eq!(sim.loadout().staged(), None, "{inventory:?} from {from:?}");
            assert_eq!(sim.loadout().inventory(), inventory, "{from:?}");
            assert_eq!(sim.loadout().rig(), before.rig(), "{from:?}");
        }
    }

    #[test]
    fn closing_the_screen_does_not_cancel_a_hand_reload() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![
            hand_reloading(Source::Inventory(0)),
            idle(),
            asking(InventoryCommand::Close),
        ];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert!(ticks[..10].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.loadout().staged(), None);
    }

    #[test]
    fn wearing_a_rig_during_a_hand_reload_returns_the_staged_magazine() {
        let mut sim = sim_wearing(
            vec![mag(30, 20)],
            vec![rig_item("rig_five"), Item::Magazine(mag(30, 30))],
        );

        run(&mut sim, &[hand_reloading(Source::Inventory(1)), idle()]);
        let staged = sim.loadout().staged().cloned();
        let mut script = vec![wearing(0), pull()];
        script.extend([idle(); 12]);
        let ticks = run(&mut sim, &script);

        assert_eq!(staged, Some(mag(30, 30)), "the reload had begun");
        assert_eq!(ticks[1], [Feedback::Fired], "the reload stopped");
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [
                rig_item("test_rig"),
                Item::Magazine(mag(30, 20)),
                Item::Magazine(mag(30, 30))
            ],
            "the old rig's magazines, then the staged one at the end"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 8)));
    }

    const OUT: &str = "rifle_mag_out";
    const IN: &str = "rifle_mag_in";
    const CHARGE: &str = "rifle_charge";

    /// The placeholder player body's upper-body action on a tick: its clip and its playback.
    type Action = Option<(String, moho_level::anim::ClipPlayer)>;

    /// What one tick of a staged reload showed.
    struct Shown {
        feedback: Vec<Feedback>,
        action: Action,
    }

    impl Shown {
        fn clip(&self) -> Option<&str> {
            self.action.as_ref().map(|(name, _)| name.as_str())
        }

        fn finished(&self, model: &moho_level::Model) -> bool {
            self.action
                .as_ref()
                .is_some_and(|(_, player)| player.is_finished(model))
        }
    }

    fn action_of(sim: &SearchlightSim, model: &moho_level::Model) -> Action {
        let player = sim.player_animator()?.action()?;
        let name = model.clips()[player.clip()].name()?.to_owned();
        Some((name, player.clone()))
    }

    /// Ticks once per command in `script`, noting the feedback and the player's action each tick.
    fn show(
        sim: &mut SearchlightSim,
        model: &moho_level::Model,
        script: &[SearchlightCommand],
    ) -> Vec<Shown> {
        script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                Shown {
                    feedback: sim.drain_feedback(),
                    action: action_of(sim, model),
                }
            })
            .collect()
    }

    fn ticked(count: u32) -> moho_level::anim::Playback {
        moho_level::anim::Playback::Ticks(
            std::num::NonZeroU32::new(count).expect("a stage of ticks"),
        )
    }

    /// A sim with the placeholder player body on open ground, settled, whose reload stages take
    /// `remove`, `seat` and `charge` ticks.
    fn staged_sim(
        config: SimConfig,
        (remove, seat, charge): (u32, u32, u32),
    ) -> (SearchlightSim, Arc<moho_level::Model>) {
        let mut config = config;
        config.remove_ticks = remove;
        config.seat_ticks = seat;
        config.charge_ticks = charge;
        let model = held_model();
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        hold(&mut sim, &idle(), 5);
        sim.drain_feedback();
        (sim, model)
    }

    fn staged_key_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        times: (u32, u32, u32),
    ) -> (SearchlightSim, Arc<moho_level::Model>) {
        staged_sim(test_config(rifle, spares), times)
    }

    fn sprinting_now() -> SearchlightCommand {
        sprinting(false)
    }

    fn feedback_ticks(shown: &[Shown], wanted: &Feedback) -> Vec<usize> {
        shown
            .iter()
            .enumerate()
            .filter(|(_, tick)| tick.feedback.contains(wanted))
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn a_tactical_reload_plays_out_then_in_and_ends_when_the_rifle_can_fire() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[0].clip(), Some(OUT));
        assert_eq!(
            shown[0]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(4)),
            "the out clip is stretched to the remove ticks"
        );
        assert_eq!(shown[2].clip(), Some(OUT));
        assert_eq!(shown[7].clip(), Some(IN));
        assert_eq!(
            shown[7]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(6)),
            "the in clip is stretched to the seat ticks"
        );
        assert!(!shown[9].finished(&model), "the seat clip still has a tick");
        assert!(
            shown[10].finished(&model),
            "the seat clip shows its last pose on the tick the rifle can fire"
        );
        assert_eq!(shown[10].clip(), Some(IN));
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [10]);
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHARGE)),
            "a chambered round skips the charge"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn an_empty_reload_plays_out_in_and_charge() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[2].clip(), Some(OUT));
        assert_eq!(shown[7].clip(), Some(IN));
        assert_eq!(shown[11].clip(), Some(CHARGE));
        assert_eq!(
            shown[11]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(3)),
            "the charge clip is stretched to the charge ticks"
        );
        assert!(!shown[12].finished(&model));
        assert!(
            shown[13].finished(&model),
            "the charge clip shows its last pose on the tick the rifle can fire"
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [13]);
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    #[test]
    fn a_longer_seat_time_stretches_the_seat_clip_to_the_same_end_tick() {
        let (mut base, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 8, 3));
        let (mut slower, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 10, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let normal = show(&mut base, &model, &script);
        let stretched = show(&mut slower, &model, &script);

        let progress = |shown: &[Shown]| {
            let (name, player) = shown[6].action.as_ref().expect("the seat is playing");
            assert_eq!(name, IN);
            player.time()
        };
        let ratio = progress(&stretched) / progress(&normal);
        assert!(
            (ratio - 0.8).abs() < 1e-4,
            "25% longer plays 25% slower, got {ratio}"
        );
        assert_eq!(feedback_ticks(&normal, &Feedback::ReloadDone), [12]);
        assert_eq!(feedback_ticks(&stretched, &Feedback::ReloadDone), [14]);
        assert!(normal[12].finished(&model));
        assert!(!normal[11].finished(&model));
        assert!(stretched[14].finished(&model));
        assert!(!stretched[13].finished(&model));
    }

    fn leg_nodes(model: &moho_level::Model, pose: &Pose) -> Vec<glam::Affine3A> {
        ["thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r"]
            .into_iter()
            .map(|bone| {
                let at = model
                    .nodes()
                    .iter()
                    .position(|node| node.name.as_deref() == Some(bone))
                    .unwrap_or_else(|| panic!("the body has {bone}"));
                pose.nodes()[at]
            })
            .collect()
    }

    #[test]
    fn a_reload_while_walking_keeps_the_legs_on_the_walk_clip() {
        let (mut reloading, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut control, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        hold(&mut reloading, &walk_forward(), 40);
        hold(&mut control, &walk_forward(), 40);
        let reload_walking = SearchlightCommand {
            reload: true,
            ..walk_forward()
        };

        let walk = walk_forward();
        let mut arms_differ = false;
        for tick in 0..10 {
            let command = if tick == 0 { &reload_walking } else { &walk };
            reloading.tick(command, DT);
            control.tick(&walk, DT);

            // The legs follow the ground speed, so the reload must leave the clip the
            // control sim plays alone.
            assert_eq!(
                base_clip(&reloading, &model),
                base_clip(&control, &model),
                "tick {tick}"
            );
            let (a, b) = (
                reloading.player_pose().expect("a body"),
                control.player_pose().expect("a body"),
            );
            assert_eq!(leg_nodes(&model, &a), leg_nodes(&model, &b), "tick {tick}");
            arms_differ |= a != b;
        }
        assert!(arms_differ, "the arms played the reload");
        assert_eq!(
            action_of(&reloading, &model)
                .map(|(name, _)| name)
                .as_deref(),
            Some(IN)
        );
    }

    #[test]
    fn sprinting_after_the_remove_leaves_no_magazine_and_the_old_one_stowed() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 5]);

        let before = show(&mut sim, &model, &script);
        let mid_seat = (sim.is_reloading(), action_of(&sim, &model).is_some());
        let cut = show(&mut sim, &model, &[sprinting_now()]);
        let rest = show(&mut sim, &model, &[idle(); 12]);

        assert_eq!(mid_seat, (true, true), "the seat was under way");
        assert!(!sim.is_reloading(), "the reload stopped on the sprint tick");
        assert_eq!(cut[0].action, None, "the hands hold the rifle");
        assert_eq!(sim.rifle().magazine(), None, "the old magazine is out");
        assert!(sim.rifle().is_chambered(), "only the chambered round is in");
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 9))],
            "the old magazine is in the inventory"
        );
        assert_eq!(
            sim.rig().slots(),
            [Some(mag(30, 30))],
            "the spare was never taken"
        );
        assert!(
            before
                .iter()
                .chain(&cut)
                .chain(&rest)
                .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
            "the reload never finished"
        );
        assert!(rest.iter().all(|tick| tick.action.is_none()));
    }

    #[test]
    fn sprinting_during_the_charge_cuts_it_and_leaves_the_chamber_empty() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 11]);

        let before = show(&mut sim, &model, &script);
        let cut = show(&mut sim, &model, &[sprinting_now()]);

        assert_eq!(before[11].clip(), Some(CHARGE), "the charge was running");
        assert!(!sim.is_reloading());
        assert_eq!(cut[0].action, None);
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 30)),
            "the seat stayed done"
        );
        assert!(!sim.rifle().is_chambered(), "the charge did not finish");
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the remove stayed done"
        );
    }

    #[test]
    fn firing_mid_reload_with_a_round_chambered_interrupts_and_fires_it() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload(), idle(), pull()];
        script.extend([idle(); 14]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(feedback_ticks(&shown, &Feedback::Fired), [2]);
        assert_eq!(
            shown[2].action, None,
            "the reload clip stopped with the reload"
        );
        assert!(!sim.is_reloading());
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            Vec::<usize>::new()
        );
        assert_eq!(
            sim_rounds(&sim),
            (true, 8),
            "one round spent, the magazine kept"
        );
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn firing_after_the_remove_fires_the_chambered_round_from_a_rifle_with_no_magazine() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 5]);
        script.extend([pull(), idle(), idle(), idle(), pull()]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(feedback_ticks(&shown, &Feedback::Fired), [6]);
        assert_eq!(feedback_ticks(&shown, &Feedback::Dry), [10]);
        assert_eq!(sim.rifle().magazine(), None);
        assert!(!sim.rifle().is_chambered());
        assert!(!sim.is_reloading());
    }

    #[test]
    fn a_pull_during_an_empty_reload_changes_nothing() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([pull(); 12]);
        script.push(idle());

        let shown = show(&mut sim, &model, &script);

        assert!(
            shown[..13].iter().all(|tick| tick.feedback.is_empty()),
            "no shot and no dry click while an empty chamber reloads"
        );
        assert_eq!(shown[12].clip(), Some(CHARGE), "the reload carried on");
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [13]);
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    #[test]
    fn reloading_a_rifle_with_no_magazine_seats_and_takes_only_the_seat_time() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut cut = vec![reload()];
        cut.extend([idle(); 5]);
        cut.push(sprinting_now());
        show(&mut sim, &model, &cut);
        assert_eq!(
            sim.rifle().magazine(),
            None,
            "the reload was cut after the remove"
        );
        let mut again = vec![reload()];
        again.extend([idle(); 7]);

        let shown = show(&mut sim, &model, &again);

        assert_eq!(shown[0].clip(), Some(IN), "the remove is not played again");
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [6],
            "only the seat's ticks"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert!(
            shown
                .iter()
                .all(|tick| tick.clip() != Some(OUT) && tick.clip() != Some(CHARGE)),
            "no remove and no charge with a round chambered"
        );
    }

    #[test]
    fn reloading_a_rifle_with_no_magazine_and_an_empty_chamber_seats_then_charges() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut cut = vec![reload()];
        cut.extend([idle(); 5]);
        cut.push(sprinting_now());
        cut.push(pull());
        cut.extend([idle(); 4]);
        show(&mut sim, &model, &cut);
        assert_eq!(
            sim_rounds_or_none(&sim),
            (false, None),
            "no magazine, no round"
        );
        let mut again = vec![reload()];
        again.extend([idle(); 10]);

        let shown = show(&mut sim, &model, &again);

        assert_eq!(shown[0].clip(), Some(IN));
        assert_eq!(shown[7].clip(), Some(CHARGE));
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [9],
            "the seat and the charge, no remove"
        );
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    /// Whether a round is chambered and the rounds in the magazine, `None` with no magazine.
    fn sim_rounds_or_none(sim: &SearchlightSim) -> (bool, Option<u32>) {
        (
            sim.rifle().is_chambered(),
            sim.rifle().magazine().map(Magazine::rounds),
        )
    }

    #[test]
    fn a_cut_seat_restarts_and_leaves_the_spare_in_the_rig() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 7]);
        show(&mut sim, &model, &script);
        let mid_seat = action_of(&sim, &model).map(|(name, player)| (name, player.time()));

        show(&mut sim, &model, &[sprinting_now()]);
        let spare_after_the_cut = sim.rig().slots().to_vec();
        let mut again = vec![reload()];
        again.extend([idle(); 7]);
        let shown = show(&mut sim, &model, &again);

        let (name, time) = mid_seat.expect("the seat was playing");
        assert_eq!(name, IN);
        assert!(time > 0.0, "the seat was under way");
        assert_eq!(
            spare_after_the_cut,
            [Some(mag(30, 30))],
            "the spare is back in the rig"
        );
        assert_eq!(shown[0].clip(), Some(IN));
        assert_eq!(
            shown[0].action.as_ref().map(|(_, player)| player.time()),
            Some(0.0),
            "the seat starts from its beginning"
        );
        assert!(!shown[5].finished(&model));
        assert!(
            shown[6].finished(&model),
            "a whole seat's ticks, not what was left"
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [6]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 9))]);
    }

    #[test]
    fn an_interrupted_hand_reload_returns_the_staged_magazine_to_the_inventory() {
        for (cut_after, rifle_magazine, inventory) in [
            (3, Some(mag(30, 9)), vec![Item::Magazine(mag(30, 30))]),
            (
                7,
                None,
                vec![Item::Magazine(mag(30, 9)), Item::Magazine(mag(30, 30))],
            ),
        ] {
            let config = {
                let mut config = test_config(rifle_with(10), vec![]);
                config.loadout = config
                    .loadout
                    .with_inventory(vec![Item::Magazine(mag(30, 30))]);
                config
            };
            let (mut sim, model) = staged_sim(config, (5, 5, 3));
            let mut script = vec![hand_reloading(Source::Inventory(0))];
            script.extend(vec![idle(); cut_after]);
            show(&mut sim, &model, &script);
            assert!(
                sim.is_reloading(),
                "cut after {cut_after}: it was under way"
            );

            let cut = show(&mut sim, &model, &[sprinting_now()]);
            let rest = show(&mut sim, &model, &[idle(); 12]);

            assert!(!sim.is_reloading(), "cut after {cut_after}");
            assert_eq!(cut[0].action, None, "cut after {cut_after}");
            assert_eq!(sim.loadout().staged(), None, "cut after {cut_after}");
            assert_eq!(
                sim.loadout().inventory(),
                inventory,
                "cut after {cut_after}"
            );
            assert_eq!(
                sim.rifle().magazine().cloned(),
                rifle_magazine,
                "cut after {cut_after}"
            );
            assert!(
                rest.iter()
                    .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
                "cut after {cut_after}"
            );
        }
    }

    #[test]
    fn reload_with_an_empty_rig_still_charges_a_loaded_magazine() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        rifle.fire();
        rifle
            .seat(mag(30, 5))
            .expect("the spare fits the open well");
        let (mut sim, model) = staged_key_sim(rifle, vec![], (4, 6, 3));
        assert_eq!(sim_rounds_or_none(&sim), (false, Some(5)));
        let mut script = vec![reload()];
        script.extend([idle(); 4]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[0].clip(), Some(CHARGE), "only the charge plays");
        assert!(
            shown
                .iter()
                .all(|tick| tick.clip() != Some(OUT) && tick.clip() != Some(IN))
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [3]);
        assert_eq!(sim_rounds_or_none(&sim), (true, Some(4)));
    }

    #[test]
    fn a_zero_tick_charge_completes_on_the_tick_the_seat_ends() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 0));
        let mut script = vec![reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [10],
            "no extra tick for a charge of no ticks"
        );
        assert_eq!(shown[10].clip(), Some(IN));
        assert!(shown[10].finished(&model));
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHARGE)),
            "a stage of no ticks plays no clip"
        );
        assert_eq!(sim_rounds(&sim), (true, 29), "the chamber is loaded");
    }

    #[test]
    fn a_magazine_check_on_a_rifle_with_no_magazine_reports_none() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        let mut sim = arena_sim(rifle, vec![]);

        let ticks = run(&mut sim, &[check()]);

        let [Feedback::MagazineCheck(reading)] = &ticks[0][..] else {
            panic!("one magazine check expected, got {:?}", ticks[0]);
        };
        assert_eq!(*reading, MagazineReading::of(None, true));
        assert_eq!(reading.band(), None);
        assert_eq!(reading.rounds(), None);
        assert!(reading.chambered(), "the chambered round is still reported");
    }

    const CHECK: &str = "rifle_check";

    /// The tick the test config's check looks on.
    const LOOK: usize = crate::test_support::TEST_CHECK_LOOK_TICK as usize;

    fn level_of(rounds: u32) -> Feedback {
        Feedback::MagazineCheck(MagazineReading::of(Some(&mag(30, rounds)), true))
    }

    fn any_check_reported(shown: &[Shown]) -> bool {
        shown.iter().any(|tick| {
            tick.feedback
                .iter()
                .any(|fb| matches!(fb, Feedback::MagazineCheck(_)))
        })
    }

    #[test]
    fn a_check_reports_the_level_on_the_look_tick_not_the_press() {
        let mut sim = arena_sim(rifle_with(10), vec![]);
        let mut script = vec![check()];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..LOOK].iter().all(Vec::is_empty),
            "nothing is read before the look: {ticks:?}"
        );
        assert_eq!(ticks[LOOK], [level_of(9)]);
        assert!(
            ticks[LOOK + 1..].iter().all(Vec::is_empty),
            "the level is reported once: {ticks:?}"
        );
    }

    #[test]
    fn a_check_while_walking_keeps_the_legs_on_the_walk_clip() {
        let (mut checking, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        let (mut control, _) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        hold(&mut checking, &walk_forward(), 40);
        hold(&mut control, &walk_forward(), 40);
        checking.drain_feedback();
        let check_walking = SearchlightCommand {
            check: true,
            ..walk_forward()
        };

        let walk = walk_forward();
        let mut arms_differ = false;
        let mut readings = Vec::new();
        for tick in 0..6 {
            let command = if tick == 0 { &check_walking } else { &walk };
            checking.tick(command, DT);
            control.tick(&walk, DT);
            readings.push(checking.drain_feedback());

            assert_eq!(
                base_clip(&checking, &model),
                base_clip(&control, &model),
                "tick {tick}: the legs keep the control's clip"
            );
            let (a, b) = (
                checking.player_pose().expect("a body"),
                control.player_pose().expect("a body"),
            );
            assert_eq!(leg_nodes(&model, &a), leg_nodes(&model, &b), "tick {tick}");
            arms_differ |= a != b;
            assert_eq!(
                action_of(&checking, &model)
                    .map(|(name, _)| name)
                    .as_deref(),
                Some(CHECK),
                "tick {tick}: the arms play the check"
            );
        }

        assert!(arms_differ, "the arms played the check");
        assert_eq!(readings[LOOK], [level_of(9)], "the walk does not cancel it");
    }

    #[test]
    fn a_pull_during_a_check_cancels_it_and_fires_the_chambered_round() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        let mut script = vec![check(), idle(), pull()];
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
        assert_eq!(shown[2].feedback, [Feedback::Fired]);
        assert_eq!(shown[2].action, None, "the check's clip is dropped");
        assert!(!any_check_reported(&shown), "no readout: {:?}", shown.len());
        assert_eq!(sim_rounds(&sim), (true, 8), "one round was spent");
    }

    #[test]
    fn a_pull_on_an_empty_chamber_during_a_check_cancels_it_and_dry_fires() {
        let (mut sim, model) = staged_key_sim(rifle_with(1), vec![], (4, 6, 3));
        let mut script = vec![pull(), idle(), idle(), check(), idle(), pull()];
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[0].feedback, [Feedback::Fired]);
        assert_eq!(shown[4].clip(), Some(CHECK), "the check was playing");
        assert_eq!(shown[5].feedback, [Feedback::Dry]);
        assert_eq!(shown[5].action, None, "the check's clip is dropped");
        assert!(!any_check_reported(&shown), "no readout");
        assert_eq!(sim_rounds(&sim), (false, 0), "nothing more was spent");
    }

    #[test]
    fn sprinting_before_the_look_cancels_the_check_with_no_readout() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
        let mut script = vec![check(), idle(), sprinting_now()];
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
        assert_eq!(shown[2].action, None, "the sprint drops the check's clip");
        assert!(!any_check_reported(&shown), "the look never came");
    }

    #[test]
    fn a_reload_during_a_check_cancels_it_and_starts_the_reload() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![check(), idle(), reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[1].clip(), Some(CHECK), "the check was playing");
        assert_eq!(shown[2].clip(), Some(OUT), "the reload starts on the press");
        assert!(!any_check_reported(&shown), "no readout");
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [12],
            "the reload takes its own ticks from the press"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    }

    #[test]
    fn switching_weapon_during_a_check_cancels_it_with_no_readout() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![check(), idle(), switching(WeaponSlot::Sidearm)];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        assert!(
            ticks
                .iter()
                .flatten()
                .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
            "no readout: {ticks:?}"
        );
        assert!(
            ticks.iter().flatten().any(|fb| *fb == Feedback::Drawn),
            "the pistol was drawn: {ticks:?}"
        );
    }

    #[test]
    fn a_check_with_no_magazine_reports_none_at_once_and_plays_nothing() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        let (mut sim, model) = staged_key_sim(rifle, vec![], (4, 6, 3));
        let mut script = vec![check()];
        script.extend([idle(); 8]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            shown[0].feedback,
            [Feedback::MagazineCheck(MagazineReading::of(None, true))],
            "on the press tick"
        );
        assert!(
            shown.iter().all(|tick| tick.action.is_none()),
            "no clip plays"
        );
        assert!(
            shown[1..].iter().all(|tick| tick.feedback.is_empty()),
            "no look follows"
        );
    }

    #[test]
    fn a_check_pressed_during_a_reload_starts_nothing() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload(), idle(), check()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[2].clip(), Some(OUT), "the reload's clip plays on");
        assert!(!any_check_reported(&shown), "no readout");
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHECK)),
            "no check clip plays"
        );
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [10],
            "the reload ran its course"
        );
    }

    #[test]
    fn a_check_pressed_while_cooling_down_or_sprinting_starts_nothing() {
        let sprinting_check = SearchlightCommand {
            check: true,
            ..sprinting_now()
        };
        let cases = [
            ("cooling down", vec![pull(), check()]),
            ("sprinting", vec![sprinting_now(), sprinting_check]),
        ];
        for (what, mut script) in cases {
            let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
            script.extend([idle(); 8]);

            let shown = show(&mut sim, &model, &script);

            assert!(!any_check_reported(&shown), "{what}: no readout");
            assert!(
                shown.iter().all(|tick| tick.clip() != Some(CHECK)),
                "{what}: no check clip plays"
            );
        }
    }

    #[test]
    fn a_check_pressed_while_drawing_starts_nothing() {
        let model = held_model();
        let mut drawing = armed_sim(pistol_worn(vec![])).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        let mut script = vec![switching(WeaponSlot::Sidearm), check()];
        script.extend([idle(); 10]);

        let shown = show(&mut drawing, &model, &script);

        assert!(
            feedback_ticks(&shown, &Feedback::Drawn).len() == 1,
            "the pistol was drawn"
        );
        assert!(!any_check_reported(&shown), "no readout");
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHECK)),
            "the check clip never plays"
        );
    }

    /// A check of `ticks` ticks looking `look_at` of the way, pressed alone on a rifle of 10 rounds:
    /// what each tick reported through `ticks + 3` ticks.
    fn check_run(ticks: u32, look_at: f32) -> Vec<Vec<Feedback>> {
        let mut config = test_config(rifle_with(10), vec![]);
        config.check_ticks = ticks;
        config.check_look_at = CheckLookAt::try_from(look_at).expect("a fraction");
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![check()];
        script.extend(std::iter::repeat_n(idle(), ticks as usize + 2));
        run(&mut sim, &script)
    }

    #[test]
    fn a_check_that_looks_at_its_very_end_reports_once_on_its_last_tick() {
        let ticks = check_run(6, 1.0);

        assert!(ticks[..6].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[6], [level_of(9)]);
        assert!(ticks[7..].iter().all(Vec::is_empty), "{ticks:?}");
    }

    #[test]
    fn a_check_of_one_tick_reports_once_on_that_tick() {
        let ticks = check_run(1, 0.5);

        assert!(ticks[0].is_empty(), "nothing on the press: {ticks:?}");
        assert_eq!(ticks[1], [level_of(9)]);
        assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
    }

    #[test]
    fn a_check_of_no_ticks_reports_the_level_once_and_is_over() {
        let ticks = check_run(0, 0.5);

        assert!(ticks[0].is_empty(), "nothing on the press: {ticks:?}");
        assert_eq!(ticks[1], [level_of(9)], "the first step looks and ends");
        assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
    }

    fn checks_reported(shown: &[Shown]) -> usize {
        shown
            .iter()
            .flat_map(|tick| &tick.feedback)
            .filter(|fb| matches!(fb, Feedback::MagazineCheck(_)))
            .count()
    }

    #[test]
    fn a_reload_pressed_on_the_look_tick_keeps_the_reading_and_starts_the_reload() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![check(), idle(), idle(), reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            shown[LOOK].feedback,
            [level_of(9)],
            "the look tick's reading"
        );
        assert_eq!(checks_reported(&shown), 1, "reported once");
        assert_eq!(
            shown[LOOK].clip(),
            Some(OUT),
            "the reload starts on that tick"
        );
        assert!(
            shown[LOOK..].iter().all(|tick| tick.clip() != Some(CHECK)),
            "no check clip plays after"
        );
        assert_eq!(sim.check_view(), None);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "the reload ran");
    }

    #[test]
    fn a_hand_reload_during_a_check_stops_it_with_no_readout() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (4, 0),
        );
        let mut script = vec![check(), idle(), hand_reloading(Source::Inventory(0))];
        script.extend([idle(); 10]);

        let mut views = Vec::new();
        let mut feedback = Vec::new();
        for command in &script {
            sim.tick(command, DT);
            views.push(sim.check_view());
            feedback.extend(sim.drain_feedback());
        }

        assert!(views[0].is_some(), "the check ran");
        assert!(
            views[2..].iter().all(Option::is_none),
            "the check stopped and never came back: {views:?}"
        );
        assert!(
            !feedback
                .iter()
                .any(|fb| matches!(fb, Feedback::MagazineCheck(_))),
            "no readout: {feedback:?}"
        );
        assert!(feedback.contains(&Feedback::ReloadDone), "the reload ran");
    }

    #[test]
    fn a_held_full_auto_trigger_cancels_a_check_and_fires() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
        let mut script = vec![check(), idle(), trigger(false)];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert!(ticks[2].contains(&Feedback::Fired), "{ticks:?}");
        assert!(
            !ticks
                .iter()
                .flatten()
                .any(|fb| matches!(fb, Feedback::MagazineCheck(_))),
            "no readout: {ticks:?}"
        );
        assert_eq!(sim.check_view(), None);
    }

    #[test]
    fn dying_during_a_check_reports_nothing_and_a_restart_checks_afresh() {
        let mut sim = arena_sim(rifle_with(10), vec![]);
        run(&mut sim, &[check(), idle()]);
        assert!(sim.check_view().is_some(), "the check was running");
        sim.kill_player();

        let dead = run(&mut sim, &[idle(); 8]);
        let restarted = run(
            &mut sim,
            &[SearchlightCommand {
                restart: true,
                ..idle()
            }],
        );
        let after_restart = sim.check_view();
        let fresh = run(&mut sim, &looked_at_check());

        assert!(
            dead.iter()
                .flatten()
                .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
            "no readout while dead: {dead:?}"
        );
        assert_eq!(after_restart, None, "the dead check did not survive");
        assert_eq!(restarted.iter().flatten().count(), 0);
        assert!(
            fresh[..LOOK].iter().all(Vec::is_empty),
            "a fresh check takes its time: {fresh:?}"
        );
        assert_eq!(fresh[LOOK], [level_of(9)]);
    }

    #[test]
    fn a_check_pressed_with_a_switch_starts_only_when_the_new_weapon_is_drawn_at_once() {
        let both = |slot| SearchlightCommand {
            check: true,
            ..switching(slot)
        };
        let mut drawing = armed_sim(pistol_worn(vec![]));
        let mut script = vec![both(WeaponSlot::Sidearm)];
        script.extend([idle(); 12]);

        let blocked = run(&mut drawing, &script);

        assert!(
            blocked
                .iter()
                .flatten()
                .all(|fb| !matches!(fb, Feedback::MagazineCheck(_))),
            "a draw blocks the check: {blocked:?}"
        );
        assert_eq!(drawing.check_view(), None);

        let mut config = pistol_worn(vec![]);
        let pistol = config
            .weapons
            .get_mut(&ItemId::new("test_pistol"))
            .expect("the pistol is defined");
        pistol.draw_ticks = 0;
        pistol.check_ticks = 4;
        let mut instant = armed_sim(config);
        let mut script = vec![both(WeaponSlot::Sidearm)];
        script.extend([idle(); 8]);

        let first = run(&mut instant, &script[..1]);
        let view = instant.check_view();
        let expected = Feedback::MagazineCheck(instant.magazine_reading());
        let rest = run(&mut instant, &script[1..]);

        assert_eq!(first[0], [Feedback::Drawn]);
        assert_eq!(
            view.map(|view| view.ticks),
            Some(4),
            "the new weapon's own check ticks"
        );
        assert!(rest[0].is_empty(), "{rest:?}");
        assert_eq!(rest[1], [expected], "its look tick is 2");
        assert!(rest[2..].iter().all(Vec::is_empty), "{rest:?}");
    }

    #[test]
    fn cancelling_after_the_look_keeps_the_reported_level() {
        for (cancel, name) in [(pull(), "a pull"), (sprinting_now(), "a sprint")] {
            let (mut sim, model) = staged_key_sim(rifle_with(10), vec![], (4, 6, 3));
            let mut script = vec![check(), idle(), idle(), idle(), cancel];
            script.extend([idle(); 8]);

            let shown = show(&mut sim, &model, &script);

            assert_eq!(shown[LOOK].feedback, [level_of(9)], "{name}: the look");
            assert_eq!(shown[LOOK + 1].action, None, "{name}: the clip is dropped");
            let readings: usize = shown
                .iter()
                .map(|tick| {
                    tick.feedback
                        .iter()
                        .filter(|fb| matches!(fb, Feedback::MagazineCheck(_)))
                        .count()
                })
                .sum();
            assert_eq!(readings, 1, "{name}: the level is not reported again");
        }
    }

    #[test]
    fn a_spare_taken_out_of_the_rig_mid_seat_stops_the_reload_and_loses_nothing() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 6]);
        script.push(asking(InventoryCommand::Move {
            from: Source::MagazineSlot(0),
            to: Place::Inventory,
        }));
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            shown[6].clip(),
            Some(IN),
            "the seat was running when the spare left"
        );
        assert!(
            shown
                .iter()
                .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
            "no ReloadDone without a magazine to seat"
        );
        assert!(
            !sim.is_reloading(),
            "the reload stopped at the end of the seat"
        );
        assert_eq!(sim.rifle().magazine(), None, "the well stays empty");
        assert!(sim.rifle().is_chambered());
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 9)), Item::Magazine(mag(30, 30))],
            "the old magazine and the spare are both kept"
        );
    }

    #[test]
    fn a_reload_pressed_while_sprinting_does_not_start() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let sprint_and_reload = SearchlightCommand {
            reload: true,
            ..sprinting_now()
        };
        let mut script = vec![sprint_and_reload, sprinting_now(), sprint_and_reload];
        script.extend([sprinting_now(); 5]);

        let shown = show(&mut sim, &model, &script);

        assert!(!sim.is_reloading());
        assert!(shown.iter().all(|tick| tick.action.is_none()));
        assert!(shown.iter().all(|tick| tick.feedback.is_empty()));
        assert_eq!(sim_rounds(&sim), (true, 9), "the rifle is untouched");
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
        let after = show(
            &mut sim,
            &model,
            &[idle(), idle(), idle(), idle(), idle(), idle()],
        );
        assert!(
            after.iter().all(|tick| tick.action.is_none()),
            "the press did not wait for the sprint to end"
        );
    }

    #[test]
    fn switching_weapon_mid_seat_leaves_the_rifle_without_a_magazine_and_it_resumes_there() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![spare.clone()]);
        config.loadout = Loadout::new(
            a_gun("test_rifle", "test", "half_mag", 15),
            config.loadout.rig().clone(),
        )
        .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        let mut sim = armed_sim(config);
        let mut script = vec![reload()];
        script.extend([idle(); 6]);
        script.push(switching(WeaponSlot::Sidearm));
        let first = run(&mut sim, &script);

        let old_magazine = a_gun("test_rifle", "test", "half_mag", 15)
            .magazine()
            .cloned()
            .expect("a loaded gun has its magazine");
        let switched = (
            sim.is_reloading(),
            sim.loadout()
                .weapon(WeaponSlot::Primary)
                .map(|rifle| (rifle.magazine().cloned(), rifle.is_chambered())),
            sim.loadout().inventory().to_vec(),
        );
        let mut resume = vec![idle(); 4];
        resume.push(switching(WeaponSlot::Primary));
        resume.extend([idle(); 9]);
        resume.push(reload());
        resume.extend([idle(); 6]);
        let rest = run(&mut sim, &resume);

        assert!(!switched.0, "the switch ended the reload");
        assert_eq!(
            switched.1,
            Some((None, true)),
            "the remove stayed done: no magazine, the chambered round kept"
        );
        assert_eq!(
            switched.2.last(),
            Some(&Item::Magazine(old_magazine)),
            "the old magazine was stowed when the remove ended"
        );
        assert!(first.iter().flatten().all(|fb| *fb != Feedback::ReloadDone));
        assert_eq!(
            ticks_with(&rest, &Feedback::ReloadDone),
            [19],
            "after the draw, a reload seats at once: the seat's 5 ticks only"
        );
        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Primary)
                .and_then(|rifle| rifle.magazine().map(Magazine::item).cloned()),
            Some(ItemId::new("rifle_spare"))
        );
    }

    #[test]
    fn wearing_a_new_rig_mid_reload_stops_the_reload_and_its_clip() {
        for (wear_after, rifle_magazine) in [(2, Some(mag(30, 9))), (6, None)] {
            let config = with_gear_to_wear(
                test_config(rifle_with(10), vec![mag(30, 20)]),
                vec![rig_item("rig_five")],
            );
            let (mut sim, model) = staged_sim(config, (4, 6, 3));
            let mut script = vec![reload()];
            script.extend(vec![idle(); wear_after]);
            show(&mut sim, &model, &script);
            assert!(
                sim.is_reloading(),
                "worn after {wear_after}: it was under way"
            );

            let worn = show(&mut sim, &model, &[wearing(0)]);
            let stopped = !sim.is_reloading();
            let quiet = show(&mut sim, &model, &[idle(); 12]);
            let mut after = vec![pull()];
            after.extend([idle(); 11]);
            let rest = show(&mut sim, &model, &after);

            assert!(
                stopped,
                "worn after {wear_after}: the reload stopped on the wear tick"
            );
            assert!(
                quiet
                    .iter()
                    .all(|tick| tick.feedback.is_empty() && tick.action.is_none()),
                "worn after {wear_after}: nothing finished or played after the wear"
            );
            assert!(!sim.is_reloading(), "worn after {wear_after}");
            assert_eq!(worn[0].action, None, "worn after {wear_after}");
            assert_eq!(
                feedback_ticks(&rest, &Feedback::Fired),
                [0],
                "worn after {wear_after}: the chambered round fires at once"
            );
            assert!(
                rest.iter()
                    .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)
                        && tick.action.is_none()),
                "worn after {wear_after}"
            );
            assert_eq!(
                sim.rifle().magazine().map(Magazine::item).cloned(),
                rifle_magazine.map(|magazine| magazine.item().clone()),
                "worn after {wear_after}"
            );
        }
    }

    #[test]
    fn two_runs_of_an_interrupted_reload_pose_the_body_the_same_every_tick() {
        let script: Vec<SearchlightCommand> = {
            let mut script = vec![reload()];
            script.extend([idle(); 6]);
            script.push(sprinting_now());
            script.push(reload());
            script.extend([idle(); 10]);
            script
        };
        let (mut first, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut second, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut control, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut moved = false;

        for (tick, command) in script.iter().enumerate() {
            first.tick(command, DT);
            second.tick(command, DT);
            control.tick(
                &SearchlightCommand {
                    reload: false,
                    ..*command
                },
                DT,
            );

            let pose = first.player_pose().expect("the first sim has a body");
            assert_eq!(Some(&pose), second.player_pose().as_ref(), "tick {tick}");
            assert_eq!(
                first.player_animator(),
                second.player_animator(),
                "tick {tick}"
            );
            moved |= Some(&pose) != control.player_pose().as_ref();
        }

        assert!(
            moved,
            "the reload clips moved the body from the same inputs with no reload"
        );
    }

    #[test]
    fn a_death_during_a_hand_reload_drops_the_staged_magazine_and_a_restart_rebuilds_the_kit() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let start = sim.loadout().clone();
        run(&mut sim, &[hand_reloading(Source::Inventory(0)), idle()]);
        assert!(sim.loadout().staged().is_some(), "the reload had begun");

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);
        let ticks = run(&mut sim, &[idle(); 12]);

        assert_eq!(sim.loadout(), &start);
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
    }

    #[test]
    fn a_hand_reload_begun_in_a_cooldown_blocks_pulls_until_it_ends_and_leaves_no_cooldown() {
        for cooldown_ticks in [3, 30] {
            let mut config = test_config(rifle_with(1), vec![]);
            config.cooldown_ticks = cooldown_ticks;
            config.loadout = config
                .loadout
                .with_inventory(vec![Item::Magazine(mag(30, 30))]);
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
            let mut script = vec![pull(), hand_reloading(Source::Inventory(0))];
            script.extend([pull(); 9]);
            script.push(pull());
            script.push(pull());

            let ticks = run(&mut sim, &script);

            for (i, fb) in ticks.iter().enumerate().take(11).skip(1) {
                assert!(
                    !fb.contains(&Feedback::Fired) && !fb.contains(&Feedback::Dry),
                    "cooldown {cooldown_ticks}: tick {i} acted during the reload: {fb:?}"
                );
            }
            assert_eq!(ticks[0], [Feedback::Fired]);
            assert_eq!(ticks[11], [Feedback::ReloadDone, Feedback::Fired]);
            assert_eq!(
                ticks[12],
                [],
                "the ordinary cooldown still applies after a shot"
            );
        }
    }

    #[test]
    fn a_sprint_cut_reload_leaves_the_last_shots_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        let (mut sim, _) = staged_sim(config, (4, 6, 3));
        let sprint_and_pull = SearchlightCommand {
            fire: true,
            ..sprinting_now()
        };
        let mut script = vec![pull(), reload(), sprint_and_pull];
        script.extend([pull(); 5]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 6], "the 6-tick cooldown is not cut");
    }

    #[test]
    fn a_rig_swap_cut_reload_leaves_the_last_shots_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        config.remove_ticks = 4;
        config.seat_ticks = 6;
        config.charge_ticks = 3;
        let config = with_gear_to_wear(config, vec![rig_item("rig_five")]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![pull(), reload(), wearing(0)];
        script.extend([pull(); 5]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 6], "the 6-tick cooldown is not cut");
    }

    #[test]
    fn a_reload_of_no_ticks_begun_in_a_cooldown_leaves_the_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        let (mut sim, _) = staged_sim(config, (0, 0, 0));
        let mut script = vec![pull(), reload()];
        script.extend([pull(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[1], [Feedback::ReloadDone]);
        assert_eq!(fired_on(&ticks), [0, 6]);
    }

    #[test]
    fn a_hand_reload_the_weapon_has_no_use_for_changes_the_inventory_not_at_all() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        rifle.fire();
        rifle.seat(mag(30, 5)).expect("the well is open");
        let inventory = vec![Item::Magazine(mag(30, 30)), rag()];
        let mut sim = hand_reload_sim(rifle, vec![], inventory.clone(), (10, 4));

        run(&mut sim, &[hand_reloading(Source::Inventory(0))]);

        assert!(!sim.is_reloading());
        assert_eq!(sim.loadout().inventory(), inventory.as_slice());
        assert_eq!(sim.loadout().staged(), None);
    }

    #[test]
    fn a_pull_that_cuts_a_key_reload_still_waits_out_the_last_shots_cooldown() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 3;
        let (mut sim, _) = staged_sim(config, (4, 6, 3));

        let ticks = run(&mut sim, &[pull(), reload(), pull(), pull()]);

        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[2], [], "the cooldown of tick 0's shot still holds");
        assert_eq!(ticks[3], [Feedback::Fired], "it ends on its own tick");
        assert!(!sim.is_reloading(), "the pull cut the reload");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove never finished"
        );
        assert_eq!(sim.loadout().inventory(), []);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn a_pull_that_cuts_a_hand_reload_still_waits_out_the_last_shots_cooldown() {
        let mut config = test_config(rifle_with(10), vec![]);
        config.cooldown_ticks = 3;
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 30))]);
        let (mut sim, _) = staged_sim(config, (4, 6, 3));

        let ticks = run(
            &mut sim,
            &[pull(), hand_reloading(Source::Inventory(0)), pull(), pull()],
        );

        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[2], [], "the cooldown of tick 0's shot still holds");
        assert_eq!(ticks[3], [Feedback::Fired], "it ends on its own tick");
        assert!(!sim.is_reloading(), "the pull cut the reload");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove never finished"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 30))],
            "the staged magazine went back"
        );
    }

    #[test]
    fn sprinting_on_the_tick_the_remove_would_end_cuts_it() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 3]);

        let before = show(&mut sim, &model, &script);
        let cut = show(&mut sim, &model, &[sprinting_now()]);

        assert_eq!(before[3].clip(), Some(OUT), "the remove was running");
        assert!(!sim.is_reloading());
        assert_eq!(cut[0].action, None, "no clip plays");
        assert!(sim.rifle().magazine().is_some(), "nothing was taken out");
        assert_eq!(sim.loadout().inventory(), []);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn a_key_reload_over_carry_capacity_still_stows_the_spent_magazine_last() {
        let config =
            crate::test_support::carrying(test_config(rifle_with(10), vec![mag(30, 30)]), 60.0);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![reload()];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Other(ItemId::new("ballast")),
                Item::Magazine(mag(30, 9))
            ]
        );
    }

    #[test]
    fn a_hand_reload_while_loading_ends_the_load_then_begins() {
        // The first case hand-reloads the magazine being loaded; the second another one.
        for (loaded, staged_rounds) in [(0, 1), (1, 0)] {
            let mut sim = loading_sim(
                rifle_with(10),
                vec![],
                vec![
                    Item::Magazine(mag(30, 0)),
                    Item::Magazine(mag(30, 0)),
                    ammo_box("test_round", 10),
                ],
            );
            sim.tick(&loading(Source::Inventory(loaded), 2), DT);
            idle_for(&mut sim, L);
            assert_eq!(boxed_in(&sim, 2), Some(9), "one round went in");

            sim.tick(&hand_reloading(Source::Inventory(0)), DT);
            let after = (
                sim.loading(),
                sim.loadout().staged().map(Magazine::rounds),
                boxed_in(&sim, 1),
            );
            idle_for(&mut sim, 3 * L);

            let label = format!("loading magazine {loaded}");
            assert_eq!(after, (None, Some(staged_rounds), Some(9)), "{label}");
            assert_eq!(
                boxed_in(&sim, 1),
                Some(9),
                "{label}: no round went in later"
            );
            assert_eq!(
                sim.loadout().staged().map(Magazine::rounds),
                Some(staged_rounds)
            );
        }
    }

    #[test]
    fn a_hand_reload_while_looting_is_refused() {
        let mut config = loot_config(two_magazines());
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 30))]);
        let mut sim = looting_sim(config);
        let before = sim.loadout().clone();

        sim.tick(&hand_reloading(Source::Inventory(0)), DT);
        let refused = (sim.loadout().clone(), sim.looting());
        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.tick(&hand_reloading(Source::Inventory(0)), DT);

        assert_eq!(refused, (before, Some(0)));
        assert_eq!(
            sim.loadout().staged(),
            Some(&mag(30, 30)),
            "on the gear screen it begins"
        );
    }

    #[test]
    fn a_hand_reload_after_the_player_died_stages_nothing() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let before = sim.loadout().clone();

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&hand_reloading(Source::Inventory(0)), DT);
        let ticks = run(&mut sim, &[idle(); 12]);

        assert!(sim.player_body().is_dead());
        assert_eq!(sim.loadout(), &before);
        assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone));
    }

    #[test]
    fn a_put_in_a_slot_on_the_magazine_being_loaded_ends_the_load_and_keeps_its_rounds() {
        let mut config = crate::test_support::with_round_defs(test_config(rifle_with(5), vec![]));
        config.loadout = Loadout::new(
            rifle_with(5),
            Rig::new(ItemId::new("test_rig"), &crate::test_support::rig_spec(1)),
        )
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        assert_eq!(sim.loading(), Some(Source::Inventory(0)));

        sim.tick(
            &asking(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::MagazineSlots,
            }),
            DT,
        );
        let ended = sim.loading();
        idle_for(&mut sim, 3 * L);

        assert_eq!(ended, None);
        assert_eq!(sim.loading(), None);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 1))]);
        assert_eq!(
            boxed_in(&sim, 0),
            Some(9),
            "no round went in after the move"
        );
    }

    #[test]
    fn a_hand_reload_with_an_empty_magazine_is_allowed_and_leaves_the_chamber_as_it_was() {
        let cases = [
            (rifle_with(10), 10, (true, 0)),
            (rifle_with(0), 14, (false, 0)),
        ];
        for (rifle, done_at, expected) in cases {
            let chambered = rifle.is_chambered();
            let mut sim = hand_reload_sim(rifle, vec![], vec![Item::Magazine(mag(30, 0))], (10, 4));
            let mut script = vec![hand_reloading(Source::Inventory(0))];
            script.extend([idle(); 14]);

            let ticks = run(&mut sim, &script);

            assert!(
                ticks[..done_at].iter().all(Vec::is_empty),
                "chambered {chambered}: {ticks:?}"
            );
            assert_eq!(
                ticks[done_at],
                [Feedback::ReloadDone],
                "chambered {chambered}"
            );
            assert_eq!(
                sim.rifle().magazine(),
                Some(&mag(30, 0)),
                "chambered {chambered}"
            );
            assert_eq!(sim_rounds(&sim), expected, "chambered {chambered}");
        }
    }

    #[test]
    fn a_refused_wear_mid_hand_reload_changes_nothing_and_the_reload_finishes() {
        let inventory = || {
            vec![
                Item::Other(ItemId::new("bandage")),
                rig_item("rig_five"),
                Item::Magazine(mag(30, 30)),
            ]
        };
        for from in [0, 5] {
            let mut control = sim_wearing(vec![], inventory());
            let mut sim = sim_wearing(vec![], inventory());
            let mut wear_script = vec![hand_reloading(Source::Inventory(2)), idle(), wearing(from)];
            wear_script.extend([idle(); 8]);
            let mut control_script = vec![hand_reloading(Source::Inventory(2)), idle(), idle()];
            control_script.extend([idle(); 8]);

            let ticks = run(&mut sim, &wear_script);
            run(&mut control, &control_script);

            assert!(ticks[..10].iter().all(Vec::is_empty), "{from}: {ticks:?}");
            assert_eq!(ticks[10], [Feedback::ReloadDone], "{from}");
            assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "{from}");
            assert_eq!(sim.loadout(), control.loadout(), "{from}");
            assert_eq!(
                sim.loadout().inventory(),
                [
                    Item::Other(ItemId::new("bandage")),
                    rig_item("rig_five"),
                    Item::Magazine(mag(30, 9))
                ],
                "{from}"
            );
        }
    }

    /// Ticks of a stand-or-crouch leg: 0.3 s at 60 Hz, as shipped.
    const CROUCH_TICKS: usize = 18;

    /// Height of the standing eye above the floor, in metres.
    const STANDING_EYE: f32 = 1.63;

    /// Height of the crouched eye above the floor, in metres.
    const CROUCHED_EYE: f32 = 1.05;

    /// How far the eye may sit from a stated height and still be there, in metres.
    const EYE_TOLERANCE: f32 = 0.01;

    /// The player's eye above the point the engine calls its feet, in metres.
    fn eye_above_feet(sim: &SearchlightSim) -> f32 {
        let player = sim.player();
        sim.player_eye().y - (player.position.y - sim.body.centre_above_feet(player.stance))
    }

    /// The test tuning with the shipped crouch leg.
    fn crouching_config() -> SimConfig {
        let mut config = test_config(rifle_with(30), vec![]);
        config.move_settings.crouch_ticks = u16::try_from(CROUCH_TICKS).expect("a short leg");
        config
    }

    fn crouch_press() -> SearchlightCommand {
        SearchlightCommand {
            crouch: true,
            ..SearchlightCommand::default()
        }
    }

    /// A standing player on `world` who has landed and come to rest.
    fn settled_on(world: PhysicsWorld) -> SearchlightSim {
        let mut sim = SearchlightSim::new(world, Vec3::ZERO, &[], crouching_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim
    }

    /// A player on `world` who has pressed crouch and come to rest crouched.
    fn crouched_on(world: PhysicsWorld) -> SearchlightSim {
        let mut sim = settled_on(world);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "pressing crouch never crouched the player"
        );
        sim
    }

    #[test]
    fn crouching_lowers_the_eye_every_tick_then_rests_at_crouched_height() {
        let mut sim = settled_on(flat_floor());
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert!(
            (eyes[0] - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye starts at standing height, got {}",
            eyes[0]
        );
        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] < pair[0] - 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
        assert!(
            (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height as the leg ends, got {}",
            eyes[CROUCH_TICKS]
        );
        assert!(
            (eye_above_feet(&sim) - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye rests at crouched height, got {}",
            eye_above_feet(&sim)
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }

    #[test]
    fn a_second_crouch_press_stands_the_player_up() {
        let mut sim = crouched_on(flat_floor());
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }

        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] > pair[0] + 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
        assert!(
            (eyes[CROUCH_TICKS] - STANDING_EYE).abs() < EYE_TOLERANCE,
            "after the crouch time the eye is at standing height, got {}",
            eyes[CROUCH_TICKS]
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    }

    #[test]
    fn pressing_crouch_mid_leg_turns_the_eye_back_toward_standing() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), 8);
        let lowest = eye_above_feet(&sim);
        let mut eyes = Vec::new();

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }

        assert!(
            lowest < STANDING_EYE - 0.1 && lowest > CROUCHED_EYE + 0.1,
            "the first leg is part-way down, got {lowest}"
        );
        assert!(
            eyes[0] > lowest,
            "the eye rises on the tick of the second press: {lowest} then {}",
            eyes[0]
        );
        assert!(
            eyes.windows(2).all(|pair| pair[1] >= pair[0]),
            "the eye never dips again: {eyes:?}"
        );
        assert!(
            (eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the player is standing again, got {}",
            eye_above_feet(&sim)
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    }

    #[test]
    fn walking_crouched_covers_less_ground_than_walking_standing() {
        let mut standing = settled_on(long_floor());
        let mut crouched = crouched_on(long_floor());

        let upright = covered(&mut standing, &walking(None), 60);
        let low = covered(&mut crouched, &walking(None), 60);

        assert!(upright > 3.0, "the standing player barely moved: {upright}");
        assert!(
            low > upright * 0.45 && low < upright * 0.55,
            "crouched {low} m vs standing {upright} m: half the pace"
        );
    }

    #[test]
    fn a_crouched_player_has_a_stance_scale_of_half_on_movement_speed() {
        let mut crouched = crouched_on(flat_floor());
        let mut standing = settled_on(flat_floor());
        crouched.tick(&walking(None), DT);
        standing.tick(&walking(None), DT);

        assert_eq!(
            movement_speed(&crouched, SourceLabel::Stance),
            [Verb::Scale(0.5)]
        );
        assert_eq!(movement_speed(&standing, SourceLabel::Stance), []);
        assert!((crouched.stat(Stat::MovementSpeed) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_crouched_leaning_player_moves_at_both_scales_multiplied() {
        let mut sim = crouched_on(flat_floor());

        sim.tick(&walking(Some(LeanSide::Left)), DT);

        assert!((sim.stat(Stat::MovementSpeed) - 0.25).abs() < 1e-5);
    }

    /// A floor and a slab 1.2 m above it, over the ground from 2 to 5 m ahead of the spawn.
    fn overhang_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(-3.0, 1.2, 2.0), Vec3::new(3.0, 2.5, 5.0)),
        ])
    }

    /// Walks `sim`'s player forward until it stands at least as far as `z` along the floor.
    fn walk_to(sim: &mut SearchlightSim, z: f32) {
        for _ in 0..600 {
            if sim.player().position.z >= z {
                return;
            }
            sim.tick(&walking(None), DT);
        }
        panic!(
            "the player never reached z = {z}, it is at {:?}",
            sim.player().position
        );
    }

    #[test]
    fn a_crouched_player_walks_under_a_1_2_m_overhang() {
        let mut standing = settled_on(overhang_world());
        let mut crouched = crouched_on(overhang_world());

        hold(&mut standing, &walking(None), 120);
        walk_to(&mut crouched, 5.6);

        assert!(
            standing.player().position.z < 2.0,
            "a standing player walked into the overhang, it is at {:?}",
            standing.player().position
        );
        assert_eq!(crouched.player().stance, moho_physics::Stance::Crouch);
    }

    /// A crouched player under the middle of the overhang, who has pressed crouch there and been
    /// refused.
    fn refused_under_the_overhang() -> SearchlightSim {
        const UNDERSIDE: f32 = 1.2;
        let mut sim = crouched_on(overhang_world());
        walk_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        let mut highest = sim.player_eye().y;
        for _ in 0..(CROUCH_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "the player stood up into the overhang"
        );
        assert!(
            highest < UNDERSIDE,
            "the eye rose to {highest} m, into the 1.2 m overhang"
        );
        sim
    }

    #[test]
    fn standing_under_an_overhang_is_refused_and_not_retried() {
        let mut sim = refused_under_the_overhang();

        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "once clear of the ceiling the player stood up by itself"
        );
        assert!(
            (sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height, got {}",
            sim.player_eye().y
        );
    }

    #[test]
    fn player_stance_follows_the_body_once_a_rise_is_refused() {
        let under_overhang = refused_under_the_overhang();
        let under_gap_after_crouch = refused_under_the_gap(&crouch_press());
        let under_gap_after_prone = refused_under_the_gap(&prone_press());

        assert_eq!(under_overhang.player_stance(), Posture::Crouched);
        assert_eq!(under_gap_after_crouch.player_stance(), Posture::Prone);
        assert_eq!(under_gap_after_prone.player_stance(), Posture::Prone);
    }

    #[test]
    fn crouch_and_prone_pressed_together_want_prone_on_that_tick() {
        let mut sim = settled_for_prone_on(flat_floor());
        let both = SearchlightCommand {
            crouch: true,
            prone: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&both, DT);

        assert_eq!(sim.player_stance(), Posture::Prone);
    }

    #[test]
    fn crouching_again_once_clear_of_the_overhang_stands_up() {
        let mut sim = refused_under_the_overhang();
        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS);

        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
        assert!(
            (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height, got {}",
            sim.player_eye().y
        );
    }

    #[test]
    fn jump_while_crouched_stands_up_without_leaving_the_ground() {
        let mut sim = crouched_on(flat_floor());
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut states = Vec::new();

        for _ in 0..3 {
            sim.tick(&jump, DT);
            states.push(sim.player());
        }
        for _ in 3..(CROUCH_TICKS + 12) {
            sim.tick(&idle(), DT);
            states.push(sim.player());
        }

        for (tick, state) in states.iter().enumerate() {
            assert!(
                state.grounded && state.velocity.y.abs() < 0.5,
                "tick {}: the player left the ground, {state:?}",
                tick + 1
            );
        }
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
        assert!(
            (eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE,
            "after the crouch time the eye is at standing height, got {}",
            eye_above_feet(&sim)
        );
    }

    #[test]
    fn sprint_while_crouched_stands_up_then_sprints() {
        let mut sim = crouched_on(long_floor());
        hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
        let crouch_walk = ground_speed(&sim);
        let sprint = moving(1.0, 0.0, None, true);
        let mut rising = Vec::new();
        let mut unsettled_at_tick_1 = false;

        for tick in 1..CROUCH_TICKS {
            sim.tick(&sprint, DT);
            rising.push(ground_speed(&sim));
            if tick == 1 {
                unsettled_at_tick_1 = sim.player().from != moho_physics::Stance::Stand;
            }
        }
        let stamina_while_rising = sim.stamina();
        sim.tick(&sprint, DT);
        let after_leg = sim.player();
        let eye_after_leg = sim.player_eye().y;
        hold(&mut sim, &sprint, 30);

        assert!(
            (crouch_walk - 2.0).abs() < 0.1,
            "a crouched walk is half the 4 m/s walk, got {crouch_walk}"
        );
        assert!(
            rising.iter().all(|&speed| speed < 4.1),
            "the player sprinted while still rising: {rising:?}"
        );
        assert_eq!(
            stamina_while_rising, 5.0,
            "the rise drained stamina as if sprinting"
        );
        assert!(
            unsettled_at_tick_1,
            "the rise had not begun on the first sprint tick"
        );
        assert_eq!(after_leg.stance, moho_physics::Stance::Stand);
        assert_eq!(
            after_leg.from,
            moho_physics::Stance::Stand,
            "the leg is not settled on the 18th tick"
        );
        assert!(
            (eye_after_leg - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height on the 18th tick, got {eye_after_leg}"
        );
        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "once standing the player sprints at 7 m/s, got {}",
            ground_speed(&sim)
        );
    }

    /// Ticks of a crouch-or-prone leg: 0.7 s at 60 Hz, as shipped.
    const PRONE_TICKS: usize = 42;

    const PRONE_EYE: f32 = 0.35;

    /// The test tuning with the shipped crouch and prone legs.
    fn prone_config() -> SimConfig {
        let mut config = crouching_config();
        config.move_settings.prone_ticks = u16::try_from(PRONE_TICKS).expect("a short leg");
        config
    }

    fn prone_press() -> SearchlightCommand {
        SearchlightCommand {
            prone: true,
            ..SearchlightCommand::default()
        }
    }

    /// A standing player on `world`, on the prone tuning, who has landed and come to rest.
    fn settled_for_prone_on(world: PhysicsWorld) -> SearchlightSim {
        let mut sim = SearchlightSim::new(world, Vec3::ZERO, &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim
    }

    /// A player on `world` who has pressed prone and come to rest lying down.
    fn prone_on(world: PhysicsWorld) -> SearchlightSim {
        let mut sim = settled_for_prone_on(world);
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "pressing prone never laid the player down"
        );
        sim
    }

    /// The lowest height a box of `half` extents rotated by `rotation` and centred `centre`
    /// high reaches.
    fn box_bottom(centre: f32, rotation: Quat, half: Vec3) -> f32 {
        let reach = |axis: Vec3, half: f32| (rotation * axis).y.abs() * half;
        centre - reach(Vec3::X, half.x) - reach(Vec3::Y, half.y) - reach(Vec3::Z, half.z)
    }

    #[test]
    fn a_crouched_and_a_prone_players_posed_volumes_stand_on_the_feet_point() {
        let cases = [
            ("crouched", crouched_on(flat_floor()), Posture::Crouched),
            ("prone", prone_on(flat_floor()), Posture::Prone),
        ];

        for (name, sim, posture) in cases {
            let player = sim.player();
            let feet = player.position.y - sim.body.centre_above_feet(player.stance);
            let posed = sim
                .posed_volumes()
                .iter()
                .map(|v| box_bottom(player.position.y + v.offset.y, v.rotation, v.half_extents))
                .fold(f32::MAX, f32::min);
            let authored = searchlight_rules::pose(posture)
                .iter()
                .map(|p| box_bottom(p.offset.y, p.rotation, p.half_extents))
                .fold(f32::MAX, f32::min);

            assert!(
                (posed - (feet + authored)).abs() < 5e-4,
                "{name}: the volumes reach {posed}; the feet are at {feet} and the authored \
                 pose reaches {authored} above them"
            );
        }
    }

    #[test]
    fn a_crouch_started_in_the_air_and_landed_has_its_posed_volumes_stand_on_the_floor() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&jump_held(), DT);
        hold(&mut sim, &idle(), 5);
        assert!(!sim.player().grounded, "the player never left the ground");
        sim.tick(&crouch_press(), DT);

        hold(&mut sim, &idle(), 120);

        let player = sim.player();
        assert!(player.grounded, "the player never landed");
        assert_eq!(
            player.stance,
            moho_physics::Stance::Crouch,
            "the player is not crouched"
        );
        let feet = player.position.y - sim.body.centre_above_feet(player.stance);
        let authored = searchlight_rules::pose(Posture::Crouched)
            .iter()
            .map(|p| box_bottom(p.offset.y, p.rotation, p.half_extents))
            .fold(f32::MAX, f32::min);
        let posed = sim
            .posed_volumes()
            .iter()
            .map(|v| box_bottom(player.position.y + v.offset.y, v.rotation, v.half_extents))
            .fold(f32::MAX, f32::min);
        assert!(
            (posed - (feet + authored)).abs() < 5e-4,
            "the volumes reach {posed}; the feet are at {feet} and the authored pose reaches \
             {authored} above them"
        );
    }

    #[test]
    fn prone_from_standing_crouches_first_then_lies_down() {
        let mut sim = settled_for_prone_on(flat_floor());
        let mut states = Vec::new();
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&prone_press(), DT);
        states.push(sim.player());
        eyes.push(eye_above_feet(&sim));
        for _ in 1..(CROUCH_TICKS + PRONE_TICKS) {
            sim.tick(&idle(), DT);
            states.push(sim.player());
            eyes.push(eye_above_feet(&sim));
        }

        for (tick, state) in states[..CROUCH_TICKS].iter().enumerate() {
            assert_eq!(
                state.stance,
                moho_physics::Stance::Crouch,
                "tick {}: the player went toward prone, not crouch",
                tick + 1
            );
        }
        assert_eq!(
            states[CROUCH_TICKS - 1].from,
            moho_physics::Stance::Crouch,
            "the crouch is not settled after the crouch time"
        );
        assert!(
            (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height after the crouch time, got {}",
            eyes[CROUCH_TICKS]
        );
        assert_eq!(
            states[CROUCH_TICKS].stance,
            moho_physics::Stance::Prone,
            "the prone leg starts on the tick after the crouch settles"
        );
        assert_ne!(
            states[CROUCH_TICKS + PRONE_TICKS - 2].from,
            moho_physics::Stance::Prone,
            "the player was prone a tick before the prone time had passed"
        );
        let lying = &states[CROUCH_TICKS + PRONE_TICKS - 1];
        assert_eq!(lying.stance, moho_physics::Stance::Prone);
        assert_eq!(
            lying.from,
            moho_physics::Stance::Prone,
            "the prone leg is not settled after the prone time more"
        );
        assert!(
            (eyes[CROUCH_TICKS + PRONE_TICKS] - PRONE_EYE).abs() < EYE_TOLERANCE,
            "the eye is at prone height after both times, got {}",
            eyes[CROUCH_TICKS + PRONE_TICKS]
        );
        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] < pair[0] - 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn player_stance_is_the_target_on_the_tick_of_the_press() {
        let mut sim = settled_for_prone_on(flat_floor());
        let standing = sim.player_stance();

        sim.tick(&prone_press(), DT);

        let after_prone_press = sim.player_stance();
        let body = sim.player().stance;
        assert_eq!(standing, Posture::Standing, "a settled player stands");
        assert_eq!(
            after_prone_press,
            Posture::Prone,
            "the stance shows the target on the tick of the press"
        );
        assert_ne!(
            body,
            moho_physics::Stance::Prone,
            "the body is still on its way down, so the stance is not read off the body"
        );

        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

        assert_eq!(
            sim.player_stance(),
            Posture::Prone,
            "it stays prone once down"
        );
    }

    #[test]
    fn each_key_from_prone_ends_in_its_stance() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        // (the key, what the first ticks hold, how many ticks until the body is settled, the
        // stance it ends in)
        let rows = [
            (
                "crouch",
                crouch_press(),
                PRONE_TICKS,
                moho_physics::Stance::Crouch,
            ),
            (
                "prone",
                prone_press(),
                CROUCH_TICKS + PRONE_TICKS,
                moho_physics::Stance::Stand,
            ),
            (
                "jump",
                jump,
                CROUCH_TICKS + PRONE_TICKS,
                moho_physics::Stance::Stand,
            ),
        ];

        for (key, press, ticks, expected) in rows {
            let mut sim = prone_on(flat_floor());
            let mut grounded = Vec::new();
            let mut states = Vec::new();
            let rest = idle();

            for tick in 0..ticks {
                let held = if tick == 0 || (key == "jump" && tick < 3) {
                    &press
                } else {
                    &rest
                };
                sim.tick(held, DT);
                let state = sim.player();
                grounded.push(state.grounded && state.velocity.y.abs() < 0.5);
                states.push(state);
            }

            if expected == moho_physics::Stance::Stand {
                assert_eq!(
                    states[0].stance,
                    moho_physics::Stance::Crouch,
                    "{key} from prone goes up through crouch"
                );
                assert_ne!(
                    states[ticks - 2].from,
                    moho_physics::Stance::Stand,
                    "{key} from prone: the body stood a tick before the crouch and prone times"
                );
            }
            let state = sim.player();
            assert_eq!(state.stance, expected, "{key} from prone");
            assert_eq!(
                state.from, expected,
                "{key} from prone: the body is not settled after {ticks} ticks"
            );
            assert!(
                grounded.iter().all(|&on_the_ground| on_the_ground),
                "{key} from prone: the player left the ground, {grounded:?}"
            );
        }
    }

    #[test]
    fn sprint_from_prone_stands_through_crouch_then_sprints() {
        let mut sim = prone_on(long_floor());
        hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
        let crawl = ground_speed(&sim);
        let sprint = moving(1.0, 0.0, None, true);
        let mut rising = Vec::new();
        let mut stance_at_tick_1 = moho_physics::Stance::Prone;

        for tick in 1..(CROUCH_TICKS + PRONE_TICKS) {
            sim.tick(&sprint, DT);
            rising.push(ground_speed(&sim));
            if tick == 1 {
                stance_at_tick_1 = sim.player().stance;
            }
        }
        let stamina_while_rising = sim.stamina();
        sim.tick(&sprint, DT);
        let after_both_legs = sim.player();
        let eye_after_both_legs = sim.player_eye().y;
        hold(&mut sim, &sprint, 30);

        assert!(
            (crawl - 0.8).abs() < 0.1,
            "a crawl is a fifth of the 4 m/s walk, got {crawl}"
        );
        assert!(
            rising.iter().all(|&speed| speed < 4.1),
            "the player sprinted while still rising: {rising:?}"
        );
        assert_eq!(
            stamina_while_rising, 5.0,
            "the rise drained stamina as if sprinting"
        );
        assert_eq!(
            stance_at_tick_1,
            moho_physics::Stance::Crouch,
            "sprint from prone did not start up through crouch"
        );
        assert_eq!(after_both_legs.stance, moho_physics::Stance::Stand);
        assert_eq!(
            after_both_legs.from,
            moho_physics::Stance::Stand,
            "the legs are not settled after the crouch and prone times together"
        );
        assert!(
            (eye_after_both_legs - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height after both times, got {eye_after_both_legs}"
        );
        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "once standing the player sprints at 7 m/s, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn crawling_covers_less_ground_than_crouch_walking() {
        let mut crouched = crouched_on(long_floor());
        let mut lying = prone_on(long_floor());

        let crouch_walked = covered(&mut crouched, &walking(None), 60);
        let crawled = covered(&mut lying, &walking(None), 60);

        assert!(crawled > 0.3, "the prone player barely moved: {crawled}");
        assert!(
            crawled > crouch_walked * 0.3 && crawled < crouch_walked * 0.5,
            "crawled {crawled} m vs crouch-walked {crouch_walked} m: 0.2 against 0.5 of a walk"
        );
    }

    #[test]
    fn a_prone_player_has_a_stance_scale_of_a_fifth_on_movement_speed() {
        let mut lying = prone_on(flat_floor());
        lying.tick(&walking(None), DT);

        assert_eq!(
            movement_speed(&lying, SourceLabel::Stance),
            [Verb::Scale(0.2)]
        );
        assert!((lying.stat(Stat::MovementSpeed) - 0.2).abs() < 1e-5);
    }

    /// A floor and a slab 0.6 m above it, over the ground from 2 to 5 m ahead of the spawn.
    fn gap_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(-3.0, 0.6, 2.0), Vec3::new(3.0, 2.5, 5.0)),
        ])
    }

    /// Walks `sim`'s player forward until it is at least as far as `z` along the floor, at
    /// whatever pace its stance gives.
    fn crawl_to(sim: &mut SearchlightSim, z: f32) {
        for _ in 0..1500 {
            if sim.player().position.z >= z {
                return;
            }
            sim.tick(&walking(None), DT);
        }
        panic!(
            "the player never reached z = {z}, it is at {:?}",
            sim.player().position
        );
    }

    #[test]
    fn a_prone_player_crawls_under_a_0_6_m_gap() {
        let mut crouched = crouched_on(gap_world());
        let mut lying = prone_on(gap_world());

        hold(&mut crouched, &walking(None), 600);
        crawl_to(&mut lying, 5.6);

        assert!(
            crouched.player().position.z < 2.0,
            "a crouched player walked into the gap, it is at {:?}",
            crouched.player().position
        );
        assert_eq!(lying.player().stance, moho_physics::Stance::Prone);
    }

    /// A prone player under the middle of the gap, who has pressed `press` there and been
    /// refused.
    fn refused_under_the_gap(press: &SearchlightCommand) -> SearchlightSim {
        const UNDERSIDE: f32 = 0.6;
        let mut sim = prone_on(gap_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(press, DT);
        let mut highest = sim.player_eye().y;
        for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the player rose into the gap"
        );
        assert!(
            highest < UNDERSIDE,
            "the eye rose to {highest} m, into the 0.6 m gap"
        );
        sim
    }

    #[test]
    fn rising_under_a_low_gap_is_refused() {
        for (key, press) in [("crouch", crouch_press()), ("prone", prone_press())] {
            let mut sim = refused_under_the_gap(&press);

            crawl_to(&mut sim, 6.2);
            hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

            let state = sim.player();
            assert_eq!(
                (state.stance, state.from),
                (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
                "{key}: once clear of the gap the player rose by itself"
            );
        }
    }

    #[test]
    fn crouching_again_once_clear_of_the_gap_rises_to_crouch() {
        let mut sim = refused_under_the_gap(&crouch_press());
        crawl_to(&mut sim, 6.2);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), PRONE_TICKS);

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
        // Measured from the body's own feet (the hull centre less its height), since a long crawl
        // leaves the hull resting a skin above the floor.
        let feet = state.position.y - sim.body.centre_above_feet(state.stance);
        let eye_over_the_feet = sim.player_eye().y - feet;
        assert!(
            (eye_over_the_feet - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height over the feet, got {eye_over_the_feet}"
        );
    }

    #[test]
    fn the_prone_key_from_prone_under_a_1_2_m_overhang_rises_to_crouch_and_stays() {
        let mut sim = prone_on(overhang_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let mut highest = sim.player_eye().y;

        sim.tick(&prone_press(), DT);
        for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        let under = sim.player();
        assert_eq!(
            (under.stance, under.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "the prone key under the overhang should rise to crouch and no further"
        );
        assert!(
            highest < 1.2,
            "the eye rose to {highest} m, into the overhang"
        );
        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS + CROUCH_TICKS);
        let clear = sim.player();
        assert_eq!(
            (clear.stance, clear.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "once clear of the overhang the player stood up by itself"
        );
    }

    #[test]
    fn a_second_prone_press_during_the_crouch_half_ends_standing_never_prone() {
        let mut sim = settled_for_prone_on(flat_floor());
        let mut stances = Vec::new();

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = if tick == 1 || tick == 5 {
                prone_press()
            } else {
                idle()
            };
            sim.tick(&command, DT);
            stances.push(sim.player().stance);
        }

        assert!(
            !stances.contains(&moho_physics::Stance::Prone),
            "the player reached prone: {stances:?}"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
        );
    }

    #[test]
    fn a_crouch_press_during_the_prone_leg_ends_settled_crouched() {
        let mut sim = settled_for_prone_on(flat_floor());

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = match tick {
                1 => prone_press(),
                25 => crouch_press(),
                _ => idle(),
            };
            sim.tick(&command, DT);
            if tick == 24 {
                assert_eq!(
                    sim.player().stance,
                    moho_physics::Stance::Prone,
                    "the prone leg was not running at tick 24"
                );
            }
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
    }

    #[test]
    fn a_jump_while_going_prone_never_leaves_the_ground_and_ends_standing() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut sim = settled_for_prone_on(flat_floor());
        let mut airborne = Vec::new();

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = match tick {
                1 => prone_press(),
                10..=12 => jump,
                _ => idle(),
            };
            sim.tick(&command, DT);
            let state = sim.player();
            if !state.grounded || state.velocity.y.abs() > 0.5 {
                airborne.push(tick);
            }
        }

        assert!(airborne.is_empty(), "left the ground on ticks {airborne:?}");
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
        );
    }

    #[test]
    fn sprint_held_while_prone_under_the_gap_stays_prone_at_crawl_pace_and_keeps_stamina() {
        let mut sim = prone_on(gap_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let stamina = sim.stamina();
        let sprint = moving(1.0, 0.0, None, true);
        let mut fastest = 0.0_f32;

        for _ in 0..120 {
            sim.tick(&sprint, DT);
            fastest = fastest.max(ground_speed(&sim));
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone)
        );
        assert!(
            fastest <= 0.8 + 0.05,
            "the player moved at {fastest} m/s, over the 0.8 m/s crawl"
        );
        assert_eq!(sim.stamina(), stamina, "the refused sprint drained stamina");
    }

    #[test]
    fn a_ray_at_each_lying_part_hits_it_at_a_yaw_that_is_no_right_angle() {
        let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let sim = turned(prone_on(flat_floor()), 1.0);

        for part in [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ] {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");

            let struck = struck_from_above(&sim, lying[slot].offset);

            assert_eq!(struck, Some(SurfaceTag::Player(part)), "yaw 1.0: {part:?}");
        }
    }

    #[test]
    fn a_standing_player_goes_prone_in_front_of_the_gap_and_crawls_under() {
        let mut sim = settled_for_prone_on(gap_world());

        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS);
        let lying = sim.player();
        crawl_to(&mut sim, 5.6);

        assert_eq!(
            (lying.stance, lying.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the legs were not done in front of the gap"
        );
        assert!(lying.position.z < 1.0, "the player was already at the gap");
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }

    #[test]
    fn targets_never_get_a_prone_stature_though_the_player_has_one() {
        let config = prone_config();

        let target = standing_or_crouching_only(config.character_body);

        assert!(
            config.character_body.prone.is_some(),
            "the player lies down"
        );
        assert_eq!(target.prone, None);
        assert_eq!(target.standing, config.character_body.standing);
        assert_eq!(target.crouched, config.character_body.crouched);
    }

    #[test]
    fn a_prone_press_just_after_take_off_still_ends_prone_after_landing() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut sim = settled_for_prone_on(flat_floor());
        let mut airborne_when_the_crouch_settled = false;

        sim.tick(&jump, DT);
        for tick in 2..=200 {
            let command = if tick == 4 { prone_press() } else { idle() };
            sim.tick(&command, DT);
            if tick == 4 + CROUCH_TICKS {
                airborne_when_the_crouch_settled = !sim.player().grounded;
            }
        }

        assert!(
            airborne_when_the_crouch_settled,
            "the crouch half settled on the ground, so this proves nothing"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the prone press was lost while the player was in the air"
        );
    }

    #[test]
    fn walking_off_a_ledge_during_the_crouch_half_still_ends_prone_after_landing() {
        // The floor ends at z = 0.5 and drops 3 m.
        let world = world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
            (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
        ]);
        let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        for _ in 0..300 {
            if sim.player().position.z >= 0.7 {
                break;
            }
            sim.tick(&walking(None), DT);
        }
        assert!(
            sim.player().grounded,
            "the player was off the ledge already"
        );
        let press = SearchlightCommand {
            prone: true,
            ..walking(None)
        };
        let mut airborne_when_the_crouch_settled = false;

        sim.tick(&press, DT);
        for tick in 2..=300 {
            sim.tick(&walking(None), DT);
            if tick == CROUCH_TICKS {
                airborne_when_the_crouch_settled = !sim.player().grounded;
            }
        }
        hold(&mut sim, &idle(), 200);

        assert!(
            airborne_when_the_crouch_settled,
            "the player was on the ground when the crouch half settled"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the prone press was lost while the player was in the air"
        );
    }

    /// A floor and a wall 0.6 m to the player's left (+X) at the spawn, running 3 m either way.
    fn wall_beside_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(0.6, 0.0, -3.0), Vec3::new(1.0, 2.0, 3.0)),
        ])
    }

    #[test]
    fn a_wall_beside_a_prone_player_stops_the_turn() {
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: 0.02,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut lying = prone_on(wall_beside_world());
        let mut standing = settled_for_prone_on(wall_beside_world());
        let mut in_the_open = prone_on(flat_floor());
        let mut furthest = f32::MIN;

        for _ in 0..120 {
            lying.tick(&turn, DT);
            furthest = furthest.max(lying.player().yaw);
        }
        hold(&mut standing, &turn, 120);
        hold(&mut in_the_open, &turn, 120);

        assert!(
            furthest > 0.5 && furthest < 0.6,
            "the lying player's view turned to {furthest} rad: a 1.8 m body 0.35 m from the wall \
             clears it only up to about 0.57 rad"
        );
        assert!(
            (standing.player().yaw - 2.4).abs() < 1e-3,
            "a standing player turns freely, got {}",
            standing.player().yaw
        );
        assert!(
            (in_the_open.player().yaw - 2.4).abs() < 1e-3,
            "a lying player in the open turns freely, got {}",
            in_the_open.player().yaw
        );
    }

    fn swing(yaw_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    /// The signed turn from yaw `before` to yaw `after`, in `(-PI, PI]`.
    fn turned_by(before: f32, after: f32) -> f32 {
        let wrapped = (after - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
        wrapped - std::f32::consts::PI
    }

    fn prone_turn_per_tick() -> f32 {
        crate::tuning::SHIPPED_STANCE.prone_turn_rate * DT
    }

    #[test]
    fn a_fast_swing_prone_turns_at_most_the_prone_rate() {
        let cap = prone_turn_per_tick();
        // (the swing asked, the turn taken); 3.0 rad stays clear of the wrap at PI.
        let rows = [(1.5, cap), (-3.0, -cap), (cap / 2.0, cap / 2.0)];

        for (asked, expected) in rows {
            let mut lying = prone_on(flat_floor());
            let before = lying.player().yaw;

            lying.tick(&swing(asked), DT);

            let turn = turned_by(before, lying.player().yaw);
            assert!(
                (turn - expected).abs() < 1e-4,
                "a swing of {asked} rad turned the lying view {turn}, expected {expected}"
            );
        }
        let mut standing = settled_for_prone_on(flat_floor());
        let before = standing.player().yaw;
        standing.tick(&swing(1.5), DT);
        let standing_turn = turned_by(before, standing.player().yaw);
        assert!(
            (standing_turn - 1.5).abs() < 1e-3,
            "a standing view turns freely, got {standing_turn}"
        );
    }

    #[test]
    fn the_excess_of_a_prone_swing_is_dropped_not_carried() {
        let mut lying = prone_on(flat_floor());
        lying.tick(&swing(1.5), DT);
        let after_swing = lying.player().yaw;

        hold(&mut lying, &idle(), 30);

        assert_eq!(lying.player().yaw, after_swing);
    }

    #[test]
    fn a_fast_swing_during_the_prone_leg_turns_at_most_the_prone_rate() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&prone_press(), DT);
        let cap = prone_turn_per_tick();

        for _ in 0..10 {
            let state = sim.player();
            assert_ne!(state.from, state.stance, "the prone leg is not running");
            let before = state.yaw;

            sim.tick(&swing(1.5), DT);

            let turn = turned_by(before, sim.player().yaw);
            assert!(
                (turn - cap).abs() < 1e-4,
                "turned {turn} in the prone leg, the cap is {cap}"
            );
        }
    }

    /// A prone player on the prone tuning who has just pressed crouch, so the prone leg runs
    /// up toward crouched.
    fn rising_from_prone() -> SearchlightSim {
        let mut sim = prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        sim.drain_feedback();
        let state = sim.player();
        assert_ne!(state.from, state.stance, "the rising leg is not running");
        sim
    }

    #[test]
    fn a_fast_swing_rising_from_prone_turns_at_most_the_prone_rate() {
        let mut sim = rising_from_prone();
        let cap = prone_turn_per_tick();

        for _ in 0..10 {
            let before = sim.player().yaw;

            sim.tick(&swing(1.5), DT);

            let turn = turned_by(before, sim.player().yaw);
            assert!(
                (turn - cap).abs() < 1e-4,
                "turned {turn} rising from prone, the cap is {cap}"
            );
        }
    }

    #[test]
    fn firing_rising_from_prone_spends_no_round() {
        let mut sim = rising_from_prone();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let mut feedback = Vec::new();

        for _ in 0..30 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the rising leg had ended");
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn pressing_prone_crouched_while_swinging_turns_at_most_the_prone_rate() {
        let mut sim = crouched_for_prone_with_a_rifle();
        let before = sim.player().yaw;
        let press_and_swing = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };

        sim.tick(&press_and_swing, DT);

        let turn = turned_by(before, sim.player().yaw);
        let cap = prone_turn_per_tick();
        assert!(
            (turn - cap).abs() < 1e-4,
            "the tick that starts the prone leg turned {turn}, the cap is {cap}"
        );
    }

    #[test]
    fn pressing_prone_standing_while_swinging_turns_freely_as_only_a_crouch_leg_starts() {
        let mut sim = settled_for_prone_on(flat_floor());
        let before = sim.player().yaw;
        let press_and_swing = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };

        sim.tick(&press_and_swing, DT);

        let turn = turned_by(before, sim.player().yaw);
        assert!(
            (turn - 1.5).abs() < 1e-3,
            "a standing player starting the crouch leg turns freely, turned {turn}"
        );
    }

    #[test]
    fn firing_held_through_a_whole_stance_change_fires_only_once_settled_at_the_target() {
        // (what, the body at the start, the key that changes it, the stance it ends in)
        let cases = [
            (
                "down to prone",
                settled_for_prone_on(flat_floor()),
                prone_press(),
                moho_physics::Stance::Prone,
            ),
            (
                "up from prone",
                prone_on(flat_floor()),
                prone_press(),
                moho_physics::Stance::Stand,
            ),
        ];

        for (what, mut sim, press, target) in cases {
            sim.drain_feedback();
            let mut settled_at = None;
            let mut first_shot = None;

            for tick in 0..150 {
                let command = SearchlightCommand {
                    fire: true,
                    ..if tick == 0 { press } else { idle() }
                };
                let rounds = sim.rifle().magazine().unwrap().rounds();

                sim.tick(&command, DT);

                let state = sim.player();
                if settled_at.is_none() && (state.from, state.stance) == (target, target) {
                    settled_at = Some(tick);
                }
                if first_shot.is_none() && sim.rifle().magazine().unwrap().rounds() < rounds {
                    first_shot = Some(tick);
                }
                sim.drain_feedback();
            }

            assert!(settled_at.is_some(), "{what}: the body never settled");
            assert_eq!(
                first_shot, settled_at,
                "{what}: the first shot is on the tick the body settles"
            );
        }
    }

    #[test]
    fn a_crouched_player_in_the_air_wanting_prone_turns_freely_until_the_prone_leg_can_start() {
        // The floor ends at z = 0.5 and drops 3 m.
        let world = world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
            (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
        ]);
        let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        for _ in 0..300 {
            if !sim.player().grounded {
                break;
            }
            sim.tick(&walking(None), DT);
        }
        let state = sim.player();
        assert!(!state.grounded, "the player never left the ledge");
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
        let cap = prone_turn_per_tick();
        let mut press = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };
        let mut airborne_ticks = 0;
        let mut capped_on_the_ground = false;

        for _ in 0..200 {
            let before = sim.player();
            let settled_crouch =
                before.from == before.stance && before.stance == moho_physics::Stance::Crouch;
            if !settled_crouch {
                break;
            }

            sim.tick(&press, DT);
            press.prone = false;

            let turn = turned_by(before.yaw, sim.player().yaw);
            if before.grounded {
                assert!(
                    (turn - cap).abs() < 1e-4,
                    "the tick the prone leg can start turned {turn}, the cap is {cap}"
                );
                capped_on_the_ground = true;
            } else {
                airborne_ticks += 1;
                assert!(
                    (turn - 1.5).abs() < 1e-3,
                    "airborne tick {airborne_ticks} turned {turn}: the body is not prone"
                );
            }
        }

        assert!(airborne_ticks > 5, "the fall was too short to pin anything");
        assert!(
            capped_on_the_ground,
            "the player never landed to start the leg"
        );
    }

    /// What one tick of a swing-and-fire did to a body, with the leg as the tick found it and
    /// left it.
    #[derive(Debug)]
    struct LegTick {
        settled_before: bool,
        settled_after: bool,
        turn: f32,
        fired: bool,
    }

    /// Ticks `sim` `count` times, `first` on the first and a plain swing-and-fire after, and
    /// records each.
    fn swing_and_fire(
        sim: &mut SearchlightSim,
        first: SearchlightCommand,
        count: usize,
    ) -> Vec<LegTick> {
        let held = SearchlightCommand {
            fire: true,
            ..swing(1.5)
        };
        (0..count)
            .map(|tick| {
                let command = if tick == 0 {
                    SearchlightCommand {
                        fire: true,
                        movement: CharacterCommand {
                            yaw_delta: 1.5,
                            ..first.movement
                        },
                        ..first
                    }
                } else {
                    held
                };
                let before = sim.player();
                let rounds = sim.rifle().magazine().unwrap().rounds();

                sim.tick(&command, DT);

                let after = sim.player();
                sim.drain_feedback();
                LegTick {
                    settled_before: before.from == before.stance,
                    settled_after: after.from == after.stance,
                    turn: turned_by(before.yaw, after.yaw),
                    fired: sim.rifle().magazine().unwrap().rounds() < rounds,
                }
            })
            .collect()
    }

    #[test]
    fn the_tick_a_prone_leg_ends_turns_capped_and_fires_only_once_settled() {
        let cap = prone_turn_per_tick();
        let cases = [
            ("rising from prone", crouch_press(), true),
            ("lying down from crouched", prone_press(), false),
        ];

        for (what, press, rising) in cases {
            let mut sim = if rising {
                prone_on(flat_floor())
            } else {
                crouched_for_prone_with_a_rifle()
            };
            sim.drain_feedback();

            let ticks = swing_and_fire(&mut sim, press, 90);

            let first_settled = ticks
                .iter()
                .position(|tick| tick.settled_after)
                .expect("the leg ends");
            let first_fired = ticks.iter().position(|tick| tick.fired);
            assert_eq!(
                first_fired,
                Some(first_settled),
                "{what}: the first shot is on the tick the leg ends: {ticks:?}"
            );
            for (i, tick) in ticks.iter().enumerate() {
                assert!(
                    !tick.fired || tick.settled_after,
                    "{what}: tick {i} fired mid-leg: {tick:?}"
                );
                let capped = !rising || !tick.settled_before || i == 0;
                let expected = if capped { cap } else { 1.5 };
                assert!(
                    (tick.turn - expected).abs() < 1e-3,
                    "{what}: tick {i} turned {} not {expected}: {tick:?}",
                    tick.turn
                );
            }
        }
    }

    #[test]
    fn reversing_a_prone_leg_mid_way_keeps_the_turn_capped_and_the_hands_busy() {
        let cap = prone_turn_per_tick();
        let mut sim = rising_from_prone();
        let mut ticks = swing_and_fire(&mut sim, SearchlightCommand::default(), 10);

        ticks.extend(swing_and_fire(&mut sim, prone_press(), 90));

        let first_settled = ticks
            .iter()
            .skip(10)
            .position(|tick| tick.settled_after)
            .map(|i| i + 10)
            .expect("the reversed leg ends");
        for (i, tick) in ticks.iter().enumerate() {
            assert!(
                (tick.turn - cap).abs() < 1e-3,
                "tick {i} turned {} not the cap {cap}: {tick:?}",
                tick.turn
            );
            assert!(
                !tick.fired || i >= first_settled,
                "tick {i} fired before the reversed leg ended at {first_settled}: {tick:?}"
            );
        }
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }

    #[test]
    fn a_fast_swing_prone_does_not_cap_the_pitch() {
        let mut lying = prone_on(flat_floor());
        let before = lying.player().pitch;
        let command = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: 0.3,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        lying.tick(&command, DT);

        let looked = (lying.player().pitch - before).abs();
        assert!(
            (looked - 0.3).abs() < 1e-4,
            "the pitch moved {looked} of the 0.3 asked"
        );
    }

    /// A crouched player on the prone tuning with a loaded rifle, at rest.
    fn crouched_for_prone_with_a_rifle() -> SearchlightSim {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "pressing crouch never crouched the player"
        );
        sim.drain_feedback();
        sim
    }

    fn fire_command() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn firing_during_the_prone_leg_spends_no_round() {
        let mut sim = crouched_for_prone_with_a_rifle();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let press_and_fire = SearchlightCommand {
            prone: true,
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut feedback = Vec::new();

        sim.tick(&press_and_fire, DT);
        feedback.extend(sim.drain_feedback());
        for _ in 0..30 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the prone leg had ended");
        assert_eq!(state.stance, moho_physics::Stance::Prone);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn firing_during_the_crouch_leg_spends_no_round() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.drain_feedback();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let crouch_and_fire = SearchlightCommand {
            crouch: true,
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut feedback = Vec::new();

        sim.tick(&crouch_and_fire, DT);
        feedback.extend(sim.drain_feedback());
        for _ in 0..5 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the crouch leg had ended");
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn firing_once_prone_fires() {
        let mut sim = crouched_for_prone_with_a_rifle();
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), PRONE_TICKS + SETTLE_TICKS);
        sim.drain_feedback();
        let rounds = sim.rifle().magazine().unwrap().rounds();

        sim.tick(&fire_command(), DT);

        assert_eq!(sim.drain_feedback(), [Feedback::Fired]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds - 1);
    }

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

    /// [`scene_aiming_at`] on the prone tuning.
    fn prone_scene_aiming_at(boxes: &[(Vec3, Vec3)], aim_at: BodyPart) -> SearchlightSim {
        let enemy = Vec3::new(0.0, 0.0, 8.0);
        let toward_crate = enemy + Vec3::new(0.0, 0.0, -0.3);
        let arena = arena_with(boxes, Vec3::ZERO, &[enemy], &[toward_crate]);
        let mut config = prone_config();
        config.enemy.patrol_speed = 0.0;
        config.enemy_aim_at = aim_at;
        SearchlightSim::with_start(arena, config, Start::Empty)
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

    /// What a ray from 3 m ahead of the player, straight at `above_feet` (in the body's facing
    /// frame, measured from the feet on a floor at y = 0), strikes first.
    fn struck_from_the_feet(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let feet = Vec3::new(state.position.x, 0.0, state.position.z);
        let forward = facing * Vec3::Z;
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: feet + facing * above_feet + forward * 3.0,
                direction: -forward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    /// `sim`'s player turned `yaw` radians and left to settle. A prone player turns at most the
    /// prone rate a tick, so the turn is spread over as many ticks as it takes.
    fn turned(mut sim: SearchlightSim, yaw: f32) -> SearchlightSim {
        let lying = sim.player().stance == moho_physics::Stance::Prone;
        let cap = prone_turn_per_tick();
        let ticks = if lying {
            (yaw.abs() / cap).ceil() as usize
        } else {
            1
        };
        let step = yaw / ticks.max(1) as f32;
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: step,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &turn, ticks.max(1));
        hold(&mut sim, &idle(), 2);
        sim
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

    /// What a ray straight down onto `above_feet` (in the body's facing frame, measured from the
    /// feet on a floor at y = 0) from 3 m over it strikes first.
    fn struck_from_above(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        let feet = Vec3::new(state.position.x, 0.0, state.position.z);
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: feet + facing * above_feet + Vec3::Y * 3.0,
                direction: Vec3::NEG_Y,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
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
        let eye_after_one = eye_above_feet(&sim);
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
        assert!((eye_above_feet(&sim) - CROUCHED_EYE).abs() < EYE_TOLERANCE);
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
        assert!((eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE);
        assert_eq!(
            struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the restarted player's head is not at standing height"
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

    use crate::test_support::{named, round_def};

    /// A magazine of `item` for `well` and `caliber` holding `rounds` of `test_round`, 30 deep, in
    /// a `test` slot.
    fn a_magazine(item: &str, well: &str, caliber: &str, rounds: u32) -> Magazine {
        let spec = MagazineSpec {
            well: MagazineWell::new(well),
            caliber: Caliber::new(caliber),
            slot: SlotKind::new("test"),
            capacity: 30,
        };
        Magazine::filled(ItemId::new(item), &spec, &ItemId::new("test_round"), rounds)
            .expect("the rounds fit the magazine")
    }

    /// The weapon `item` for `well`, loaded from a `test`-caliber magazine `magazine` holding
    /// `rounds`.
    fn a_gun(item: &str, well: &str, magazine: &str, rounds: u32) -> Firearm {
        Firearm::loaded(
            MagazineWell::new(well),
            a_magazine(magazine, well, "test", rounds),
        )
        .expect("the magazine is of the gun's well")
        .with_item(ItemId::new(item))
    }

    /// A weapon definition: `(cooldown, reload, charge, draw)` ticks, a barrel of `factor` and a
    /// muzzle `forward` metres ahead of the eye, on the eye's axis.
    fn a_def(
        well: &str,
        slot: WeaponSlotKind,
        (cooldown_ticks, reload_ticks, charge_ticks, draw_ticks): (u32, u32, u32, u32),
        factor: f32,
        forward: f32,
    ) -> FirearmDef {
        FirearmDef {
            slot,
            draw_ticks,
            one_handed: false,
            well: MagazineWell::new(well),
            fire: FireBehaviour::SemiAuto,
            cooldown_ticks,
            remove_ticks: reload_ticks / 2,
            seat_ticks: reload_ticks - reload_ticks / 2,
            charge_ticks,
            check_ticks: crate::test_support::TEST_CHECK_TICKS,
            check_look_at: crate::test_support::test_look_at(),
            muzzle_velocity_factor: VelocityFactor::try_from(factor).expect("a valid factor"),
            muzzle: MuzzleOffset::new(0.0, 0.0, forward).expect("a muzzle in range"),
        }
    }

    /// Weapon switching tuning with the rifle held and alone on the player: the rifle (draw 9,
    /// cooldown 3, reload 10), a pistol item (sidearm: draw 4, cooldown 2, reload 6, barrel 0.5,
    /// muzzle 0.4 m ahead) and an SMG item (long gun: draw 5, cooldown 2, reload 8) defined, with
    /// `spares` on the rig.
    fn armed_config(spares: Vec<Magazine>) -> SimConfig {
        let mut config = test_config(a_gun("test_rifle", "test", "rifle_mag", 10), spares);
        config.weapons = BTreeMap::from([
            (
                ItemId::new("test_rifle"),
                a_def("test", WeaponSlotKind::LongGun, (3, 10, 0, 9), 1.0, 0.87),
            ),
            (
                ItemId::new("test_pistol"),
                a_def(
                    "test_pistol",
                    WeaponSlotKind::Sidearm,
                    (2, 6, 0, 4),
                    0.5,
                    0.4,
                ),
            ),
            (
                ItemId::new("test_smg"),
                a_def("test_smg", WeaponSlotKind::LongGun, (2, 8, 0, 5), 1.0, 0.87),
            ),
        ]);
        for name in [
            "test_pistol",
            "test_smg",
            "rifle_mag",
            "half_mag",
            "rifle_spare",
            "pistol_mag",
            "pistol_spare",
            "smg_mag",
        ] {
            config
                .carry
                .items
                .insert(ItemId::new(name), named(name, weighing(0.0)));
        }
        config
            .carry
            .items
            .insert(ItemId::new("round_pistol"), round_def("test_9mm", 30));
        config
    }

    /// [`armed_config`] with a pistol of 5 rounds worn in the sidearm slot.
    fn pistol_worn(spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout =
            config
                .loadout
                .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        config
    }

    /// [`armed_config`] with the pistol (5 rounds) in hand and nothing else worn.
    fn pistol_in_hand(spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout = Loadout::holding(
            WeaponSlot::Sidearm,
            a_gun("test_pistol", "test_pistol", "pistol_mag", 5),
            config.loadout.rig().clone(),
        );
        config
    }

    fn armed_sim(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn switching(slot: WeaponSlot) -> SearchlightCommand {
        SearchlightCommand {
            switch: Some(slot),
            ..SearchlightCommand::default()
        }
    }

    fn rounds_of(sim: &SearchlightSim, slot: WeaponSlot) -> u32 {
        sim.loadout()
            .weapon(slot)
            .unwrap_or_else(|| panic!("nothing in the {slot:?} slot"))
            .magazine()
            .unwrap()
            .rounds()
    }

    fn ticks_with(ticks: &[Vec<Feedback>], wanted: &Feedback) -> Vec<usize> {
        ticks
            .iter()
            .enumerate()
            .filter(|(_, feedback)| feedback.contains(wanted))
            .map(|(tick, _)| tick)
            .collect()
    }

    /// [`armed_config`] with the SMG (cooldown 2, reload 8, draw 5) in hand with `rounds`, firing
    /// as `fire`.
    fn smg_in_hand(rounds: u32, fire: FireBehaviour, spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout = Loadout::new(
            a_gun("test_smg", "test_smg", "smg_mag", rounds),
            config.loadout.rig().clone(),
        );
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .fire = fire;
        config
    }

    /// A command with the fire input down, a press only when `pressed`.
    fn trigger(pressed: bool) -> SearchlightCommand {
        SearchlightCommand {
            fire: pressed,
            fire_held: true,
            ..SearchlightCommand::default()
        }
    }

    /// The trigger pressed on the first of `ticks` ticks and held on the rest.
    fn trigger_held_for(ticks: usize) -> Vec<SearchlightCommand> {
        (0..ticks).map(|tick| trigger(tick == 0)).collect()
    }

    #[test]
    fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(10));

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [0, 2, 4, 6, 8],
            "5 cooldowns of 2 ticks fire 5 rounds"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            4,
            "10 loaded is 9 in the magazine and 1 chambered; 5 shots leave 4"
        );
    }

    #[test]
    fn holding_the_trigger_on_a_semi_auto_weapon_fires_once() {
        let configs = [
            ("the rifle", armed_config(vec![])),
            (
                "an SMG set to semi-auto",
                smg_in_hand(10, FireBehaviour::SemiAuto, vec![]),
            ),
        ];

        for (who, config) in configs {
            let mut sim = armed_sim(config);

            let ticks = run(&mut sim, &trigger_held_for(15));

            assert_eq!(
                ticks_with(&ticks, &Feedback::Fired),
                [0],
                "{who}: 5 cooldowns held still fire one round"
            );
            assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8, "{who}");
        }
    }

    #[test]
    fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown_under_simple() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
        let script: Vec<_> = trigger_held_for(10)
            .into_iter()
            .map(|command| SearchlightCommand {
                simple: true,
                ..command
            })
            .collect();

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4, 6, 8]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 4);
    }

    #[test]
    fn a_press_that_is_also_held_fires_one_round_on_a_full_auto_weapon() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(1));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8);
    }

    #[test]
    fn a_full_auto_weapon_with_no_cooldown_fires_every_tick_until_dry_and_clicks_once() {
        let mut config = smg_in_hand(3, FireBehaviour::FullAuto, vec![]);
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .cooldown_ticks = 0;
        let mut sim = armed_sim(config);

        let ticks = run(&mut sim, &trigger_held_for(8));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 1, 2]);
        assert_eq!(ticks_with(&ticks, &Feedback::Dry), [3]);
    }

    #[test]
    fn a_trigger_held_through_a_switch_to_a_full_auto_weapon_fires_when_the_draw_ends() {
        let mut sim = armed_sim(pistol_worn_with_smg());
        let mut script = vec![trigger(true)];
        script.push(SearchlightCommand {
            fire_held: true,
            ..switching(WeaponSlot::Sidearm)
        });
        script.extend((0..6).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [0, 6],
            "the rifle fires on the press, nothing during the 5-tick draw, the SMG as it ends"
        );
        assert_eq!(ticks[6], [Feedback::Drawn, Feedback::Fired]);
    }

    #[test]
    fn releasing_the_trigger_stops_full_auto_fire() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
        let mut script = trigger_held_for(3);
        script.extend([idle(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2]);
    }

    #[test]
    fn a_new_press_on_an_empty_full_auto_weapon_reports_dry_once_more() {
        let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));
        let mut script = trigger_held_for(8);
        script.extend([idle(); 2]);
        script.extend(trigger_held_for(4));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Dry),
            [6, 10],
            "one click per press: {ticks:?}"
        );
    }

    #[test]
    fn full_auto_with_three_rounds_fires_three_and_reports_dry_once() {
        let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(10));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4]);
        assert_eq!(
            ticks_with(&ticks, &Feedback::Dry),
            [6],
            "a held trigger on an empty gun clicks once, on the first ready tick: {ticks:?}"
        );
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 0);
    }

    #[test]
    fn held_fire_during_a_reload_or_draw_fires_nothing() {
        let spare = a_magazine("smg_mag", "test_smg", "test", 30);
        let mut sim = armed_sim(smg_in_hand(0, FireBehaviour::FullAuto, vec![spare]));
        let mut script = vec![reload()];
        script.extend(trigger_held_for(9));

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..8].iter().all(Vec::is_empty),
            "no round and no dry click while reloading: {ticks:?}"
        );
        assert_eq!(
            ticks[8],
            [Feedback::ReloadDone, Feedback::Fired],
            "the held trigger fires on the tick the 8-tick reload completes"
        );
        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [8]);
    }

    #[test]
    fn held_fire_with_a_round_chambered_cuts_a_reload_and_keeps_firing_at_the_cooldown_rate() {
        let spare = a_magazine("smg_mag", "test_smg", "test", 30);
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![spare]));
        let mut script = vec![reload()];
        script.extend((0..8).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [1, 3, 5, 7],
            "the first held tick cuts the reload, then one round per 2-tick cooldown"
        );
        assert_eq!(
            ticks_with(&ticks, &Feedback::ReloadDone),
            Vec::<usize>::new()
        );
        assert!(!sim.is_reloading(), "no reload resumed by itself");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove stage never finished"
        );
    }

    #[test]
    fn held_fire_during_a_draw_fires_only_when_the_draw_ends() {
        let mut sim = armed_sim(pistol_worn_with_smg());
        let mut script = vec![SearchlightCommand {
            fire_held: true,
            ..switching(WeaponSlot::Sidearm)
        }];
        script.extend((0..6).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..5].iter().all(Vec::is_empty),
            "no round and no dry click while drawing: {ticks:?}"
        );
        assert_eq!(
            ticks[5],
            [Feedback::Drawn, Feedback::Fired],
            "the held trigger fires on the tick the 5-tick draw ends"
        );
        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [5]);
    }

    /// [`armed_config`] with a full-auto SMG of 10 rounds worn in the sidearm slot.
    fn pistol_worn_with_smg() -> SimConfig {
        let mut config = armed_config(vec![]);
        config.loadout = config
            .loadout
            .with_sidearm(a_gun("test_smg", "test_smg", "smg_mag", 10));
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .fire = FireBehaviour::FullAuto;
        config
    }

    #[test]
    fn switching_to_the_sidearm_holds_the_pistol_after_its_draw_time_and_it_fires_next() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![switching(WeaponSlot::Sidearm)];
        script.extend([idle(); 3]);
        script.push(pull());

        sim.tick(&script[0], DT);
        let held_at_the_press = sim.loadout().held_slot();
        sim.drain_feedback();
        let rest = run(&mut sim, &script[1..]);

        assert_eq!(
            held_at_the_press,
            WeaponSlot::Sidearm,
            "the pistol is in hand as the switch starts"
        );
        assert!(rest[..3].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[3], [Feedback::Drawn, Feedback::Fired]);
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Sidearm);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3, "the pistol fired");
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9, "the rifle did not");
    }

    #[test]
    fn a_pull_during_the_draw_fires_nothing() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        let ticks = run(
            &mut sim,
            &[
                switching(WeaponSlot::Sidearm),
                pull(),
                pull(),
                pull(),
                idle(),
            ],
        );

        assert!(
            ticks[..4].iter().all(Vec::is_empty),
            "no round and no dry click while drawing: {ticks:?}"
        );
        assert_eq!(ticks[4], [Feedback::Drawn]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
    }

    #[test]
    fn a_reload_during_the_draw_starts_nothing() {
        let spares = vec![
            a_magazine("rifle_spare", "test", "test", 30),
            a_magazine("pistol_spare", "test_pistol", "test", 15),
        ];
        let mut sim = armed_sim(pistol_worn(spares.clone()));

        let ticks = run(
            &mut sim,
            &[switching(WeaponSlot::Sidearm), reload(), idle()],
        );
        let busy = sim.is_reloading();
        let settled = run(&mut sim, &[idle(); 20]);

        assert!(!busy, "no reload starts mid-draw");
        assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::Dry));
        assert!(
            !settled
                .iter()
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "{settled:?}"
        );
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
    }

    #[test]
    fn the_reload_view_counts_each_stage_from_zero_and_ends_with_the_reload() {
        let (mut sim, _model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 3, 2));
        let mut views = vec![sim.reload_view()];
        let mut script = vec![reload()];
        script.extend([idle(); 7]);

        for command in &script {
            sim.tick(command, DT);
            views.push(sim.reload_view());
        }

        let view = |stage, elapsed, ticks| {
            Some(crate::fp_body::ReloadView {
                stage,
                elapsed,
                ticks,
            })
        };
        assert_eq!(
            views,
            [
                None,
                view(Stage::Remove, 0, 4),
                view(Stage::Remove, 1, 4),
                view(Stage::Remove, 2, 4),
                view(Stage::Remove, 3, 4),
                view(Stage::Seat, 0, 3),
                view(Stage::Seat, 1, 3),
                view(Stage::Seat, 2, 3),
                None,
            ]
        );
    }

    #[test]
    fn the_reload_view_is_none_while_the_weapon_is_drawn() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        sim.tick(&switching(WeaponSlot::Sidearm), DT);

        assert!(sim.is_drawing());
        assert_eq!(sim.reload_view(), None);
    }

    #[test]
    fn the_draw_takes_the_drawn_weapons_own_ticks() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![switching(WeaponSlot::Sidearm)];
        script.extend([idle(); 4]);
        script.push(switching(WeaponSlot::Primary));
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [4, 14],
            "the pistol takes 4 ticks, the rifle 9 from tick 5"
        );
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
    }

    #[test]
    fn a_switch_mid_reload_leaves_the_old_magazine_in_the_rifle() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![spare.clone()]);
        config.loadout = Loadout::new(
            a_gun("test_rifle", "test", "half_mag", 15),
            config.loadout.rig().clone(),
        )
        .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[reload(), idle(), idle(), switching(WeaponSlot::Sidearm)],
        );
        let mid = sim.is_reloading();
        let rest = run(&mut sim, &[idle(); 20]);

        assert!(!mid, "the switch ended the reload");
        assert!(
            !ticks
                .iter()
                .chain(&rest)
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "no magazine was seated"
        );
        let rifle = sim
            .loadout()
            .weapon(WeaponSlot::Primary)
            .expect("the rifle is still worn");
        assert_eq!(rifle.magazine().unwrap().item(), &ItemId::new("half_mag"));
        assert_eq!(rifle.magazine().unwrap().rounds(), 14);
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), [spare]);
        assert_eq!(sim.loadout().inventory(), []);
    }

    #[test]
    fn a_switch_mid_hand_reload_returns_a_hand_reloads_magazine_to_the_inventory() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![]);
        config.loadout = config
            .loadout
            .with_inventory(vec![rag(), Item::Magazine(spare.clone())]);
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[
                asking(InventoryCommand::HandReload {
                    from: Source::Inventory(1),
                }),
                idle(),
                switching(WeaponSlot::Sidearm),
            ],
        );
        let mid = (sim.is_reloading(), sim.loadout().staged().cloned());
        let rest = run(&mut sim, &[idle(); 20]);

        assert_eq!(mid, (false, None), "nothing is in hand or being seated");
        assert!(
            !ticks
                .iter()
                .chain(&rest)
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "no magazine was seated"
        );
        assert_eq!(
            sim.loadout().inventory(),
            [rag(), Item::Magazine(spare)],
            "the staged magazine is back at the end of the inventory"
        );
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
    }

    #[test]
    fn the_pistol_reloads_and_cools_on_its_own_numbers() {
        let spare = a_magazine("pistol_spare", "test_pistol", "test", 15);
        let mut cooling = armed_sim(pistol_in_hand(vec![]));
        let mut reloading = armed_sim(pistol_in_hand(vec![spare]));

        let shots = run(&mut cooling, &[pull(); 6]);
        let mut script = vec![reload()];
        script.extend([idle(); 5]);
        script.push(pull());
        let reloaded = run(&mut reloading, &script);

        assert_eq!(
            fired_on(&shots),
            [0, 2, 4],
            "a 2-tick cooldown, not the rifle's 3"
        );
        assert_eq!(
            reloaded[6],
            [Feedback::ReloadDone, Feedback::Fired],
            "a 6-tick reload, not the rifle's 10: {reloaded:?}"
        );
        assert!(reloaded[..6].iter().all(Vec::is_empty), "{reloaded:?}");
    }

    /// The first round in the air after one pull by `config`'s player, and where the eye was.
    fn first_round_of(config: SimConfig) -> (RoundInFlight, Vec3) {
        let mut sim = armed_sim(config);
        sim.tick(&pull(), DT);
        let round = sim
            .rounds_in_flight()
            .first()
            .cloned()
            .expect("one pull sends one round");
        (round, sim.player_eye())
    }

    #[test]
    fn the_pistol_shot_uses_its_own_muzzle_velocity_factor_and_muzzle() {
        let (rifle, rifle_eye) = first_round_of(armed_config(vec![]));
        let (pistol, pistol_eye) = first_round_of(pistol_in_hand(vec![]));

        let speeds = (
            rifle.flight.velocity.length(),
            pistol.flight.velocity.length(),
        );
        let ahead = (
            rifle.flight.position.z - rifle_eye.z,
            pistol.flight.position.z - pistol_eye.z,
        );

        assert!((speeds.0 - 940.0).abs() < 0.5, "{speeds:?}");
        assert!((speeds.1 - 470.0).abs() < 0.5, "the 0.5 barrel: {speeds:?}");
        assert!((ahead.0 - 0.87).abs() < 0.02, "{ahead:?}");
        assert!(
            (ahead.1 - 0.4).abs() < 0.02,
            "the pistol's muzzle: {ahead:?}"
        );
    }

    #[test]
    fn pistol_rounds_load_both_magazines() {
        let mut config = armed_config(vec![]);
        let twelve_deep = |item: &str, well: &str| {
            let spec = MagazineSpec {
                well: MagazineWell::new(well),
                caliber: Caliber::new("test_9mm"),
                slot: SlotKind::new("test"),
                capacity: 12,
            };
            Item::Magazine(
                Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
                    .expect("an empty magazine"),
            )
        };
        config.loadout = config.loadout.with_inventory(vec![
            twelve_deep("pistol_mag", "test_pistol"),
            twelve_deep("smg_mag", "test_smg"),
            ammo_box("round_pistol", 20),
        ]);
        let mut sim = armed_sim(config);

        sim.tick(&loading(Source::Inventory(0), 2), DT);
        idle_for(&mut sim, 20 * L);
        sim.tick(&loading(Source::Inventory(1), 2), DT);
        idle_for(&mut sim, 20 * L);

        let loaded = |index: usize| {
            let magazine = magazine_at(&sim, index);
            (
                magazine.rounds(),
                magazine
                    .round_items()
                    .iter()
                    .all(|round| *round == ItemId::new("round_pistol")),
            )
        };
        let (pistol, smg) = (loaded(0), loaded(1));
        assert!(
            pistol.0 > 0 && smg.0 > 0,
            "both magazines took rounds: {pistol:?} {smg:?}"
        );
        assert!(pistol.1 && smg.1, "only pistol rounds went in");
        assert_eq!(
            pistol.0 + smg.0 + boxed_in(&sim, 2).unwrap_or(0),
            20,
            "every round of the box is in a magazine or still in the box"
        );
    }

    #[test]
    fn an_equip_command_on_the_gear_screen_puts_the_pack_weapon_in_its_free_slot() {
        let mut config = armed_config(vec![]);
        config.loadout = config.loadout.with_inventory(vec![
            rag(),
            Item::Weapon(a_gun("test_pistol", "test_pistol", "pistol_mag", 5)),
        ]);
        let mut sim = armed_sim(config);

        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(1),
            }),
            DT,
        );

        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Sidearm)
                .and_then(Firearm::item),
            Some(&ItemId::new("test_pistol"))
        );
        assert_eq!(sim.loadout().inventory(), [rag()]);
        assert_eq!(
            sim.loadout().held_slot(),
            WeaponSlot::Primary,
            "equipping does not change what is in hand"
        );
    }

    #[test]
    fn an_equip_command_from_an_open_body_takes_its_weapon_into_a_free_slot() {
        let mut config = armed_config(vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = Remains {
            carried: vec![
                rag(),
                Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0)),
            ],
            ..Remains::default()
        };
        let mut sim = looting_sim(config);

        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::BodyCarried(1),
            }),
            DT,
        );

        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Secondary)
                .and_then(Firearm::item),
            Some(&ItemId::new("test_smg"))
        );
        assert_eq!(sim.bodies()[&0].remains.carried, [rag()]);
    }

    #[test]
    fn a_refused_switch_cancels_no_reload_starts_no_draw_and_blocks_no_fire() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        for refused in [WeaponSlot::Secondary, WeaponSlot::Primary] {
            let mut sim = armed_sim(pistol_worn(vec![spare.clone()]));

            let ticks = run(&mut sim, &[reload(), idle(), switching(refused)]);
            let rest = run(&mut sim, &[idle(); 12]);

            assert!(
                ticks
                    .iter()
                    .chain(&rest)
                    .flatten()
                    .any(|fb| *fb == Feedback::ReloadDone),
                "{refused:?}: the reload ran to its end"
            );
            assert!(
                ticks
                    .iter()
                    .chain(&rest)
                    .flatten()
                    .all(|fb| *fb != Feedback::Drawn),
                "{refused:?}: no draw started"
            );
            assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
            assert_eq!(
                sim.loadout().weapon(WeaponSlot::Primary).map(|rifle| rifle
                    .magazine()
                    .unwrap()
                    .item()
                    .clone()),
                Some(ItemId::new("rifle_spare")),
                "{refused:?}: the new magazine seated"
            );
        }
        for refused in [WeaponSlot::Secondary, WeaponSlot::Sidearm] {
            let mut sim = armed_sim(pistol_worn(vec![]));

            let ticks = run(
                &mut sim,
                &[
                    switching(WeaponSlot::Sidearm),
                    switching(refused),
                    idle(),
                    idle(),
                    idle(),
                    pull(),
                ],
            );

            assert_eq!(
                ticks_with(&ticks, &Feedback::Drawn),
                [4],
                "{refused:?}: the first draw ends on its own time and no second starts"
            );
            assert_eq!(ticks[5], [Feedback::Fired], "{refused:?}: the pull fires");
            assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3);
        }
    }

    fn pistol_twelve_deep(item: &str) -> Item {
        let spec = MagazineSpec {
            well: MagazineWell::new("test_pistol"),
            caliber: Caliber::new("test_9mm"),
            slot: SlotKind::new("test"),
            capacity: 12,
        };
        Item::Magazine(
            Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
                .expect("an empty magazine"),
        )
    }

    fn switching_and_pulling(slot: WeaponSlot) -> SearchlightCommand {
        SearchlightCommand {
            switch: Some(slot),
            fire: true,
            ..SearchlightCommand::default()
        }
    }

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
    fn a_hand_reload_during_a_draw_is_refused_and_stages_nothing() {
        let spare = Item::Magazine(a_magazine("pistol_spare", "test_pistol", "test", 15));
        let mut config = pistol_worn(vec![]);
        config.loadout = config.loadout.with_inventory(vec![spare.clone()]);
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[
                switching(WeaponSlot::Sidearm),
                asking(InventoryCommand::HandReload {
                    from: Source::Inventory(0),
                }),
            ],
        );
        let during = (
            sim.is_reloading(),
            sim.loadout().staged().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &[idle(); 20]);

        assert_eq!(during, (false, None, vec![spare.clone()]));
        assert!(
            ticks
                .iter()
                .chain(&rest)
                .flatten()
                .all(|fb| *fb != Feedback::ReloadDone),
            "no magazine was seated"
        );
        assert!(
            !sim.is_reloading(),
            "nothing latched to start after the draw"
        );
        assert_eq!(sim.loadout().inventory(), [spare]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
    }

    #[test]
    fn a_key_reload_pressed_during_a_draw_does_not_start_when_the_draw_ends() {
        let spares = vec![a_magazine("pistol_spare", "test_pistol", "test", 15)];
        let mut sim = armed_sim(pistol_worn(spares.clone()));

        let ticks = run(
            &mut sim,
            &[switching(WeaponSlot::Sidearm), idle(), reload(), idle()],
        );
        assert!(
            ticks.iter().all(Vec::is_empty),
            "no click and no reload mid-draw: {ticks:?}"
        );
        let rest = run(&mut sim, &[idle(); 4]);
        let busy_after_the_draw = sim.is_reloading();
        let settled = run(&mut sim, &[idle(); 20]);

        assert_eq!(ticks_with(&rest, &Feedback::Drawn), [0], "{rest:?}");
        assert!(!busy_after_the_draw, "the draw end did not start a reload");
        assert!(
            settled
                .iter()
                .flatten()
                .all(|fb| *fb != Feedback::ReloadDone),
            "{settled:?}"
        );
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
    }

    #[test]
    fn switching_back_mid_draw_restarts_the_draw_for_the_primary_and_the_pistol_never_fires() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![
            switching_and_pulling(WeaponSlot::Sidearm),
            pull(),
            switching_and_pulling(WeaponSlot::Primary),
        ];
        script.extend([pull(); 9]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            sim.loadout().held_slot(),
            WeaponSlot::Primary,
            "the rifle is in hand again"
        );
        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [11],
            "one Drawn, at 2 + the rifle's 9 draw ticks: {ticks:?}"
        );
        assert!(
            ticks[..11].iter().all(Vec::is_empty),
            "no shot or click before the draw ends: {ticks:?}"
        );
        assert_eq!(ticks[11], [Feedback::Drawn, Feedback::Fired]);
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Sidearm),
            4,
            "the pistol never fired"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            8,
            "the rifle fired once"
        );
    }

    #[test]
    fn switching_while_dead_does_nothing_and_a_restart_rebuilds_the_kit_with_the_primary_held() {
        let config = pistol_worn(vec![]);
        let start = config.loadout.clone();
        let mut dead_first = armed_sim(config.clone());
        dead_first.kill_player();
        dead_first.tick(&idle(), DT);
        dead_first.drain_feedback();
        let mut sim = armed_sim(config);
        sim.tick(&switching(WeaponSlot::Sidearm), DT);
        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.drain_feedback();

        let dead_ticks = run(&mut dead_first, &[switching(WeaponSlot::Sidearm), idle()]);
        sim.tick(&switching(WeaponSlot::Primary), DT);
        let held_dead = sim.loadout().held_slot();
        sim.tick(&restart_now(), DT);
        sim.drain_feedback();
        let rebuilt = sim.loadout().clone();
        let after = run(&mut sim, &[pull()]);

        assert_eq!(dead_first.loadout().held_slot(), WeaponSlot::Primary);
        assert!(dead_ticks.iter().all(Vec::is_empty), "{dead_ticks:?}");
        assert_eq!(
            held_dead,
            WeaponSlot::Sidearm,
            "a switch while dead changes nothing"
        );
        assert_eq!(rebuilt, start);
        assert_eq!(rebuilt.held_slot(), WeaponSlot::Primary);
        assert_eq!(after[0], [Feedback::Fired], "no draw is running: {after:?}");
    }

    fn weighted(mut config: SimConfig) -> SimConfig {
        for (name, kg) in [("test_smg", 2.0), ("smg_mag", 0.5)] {
            config
                .carry
                .items
                .insert(ItemId::new(name), named(name, weighing(kg)));
        }
        config
    }

    #[test]
    fn equipping_from_the_inventory_leaves_the_load_and_from_a_body_raises_it_by_that_weapon() {
        let smg = || Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0));
        let mut packed = weighted(armed_config(vec![]));
        packed.loadout = packed.loadout.with_inventory(vec![rag(), smg()]);
        let mut sim = armed_sim(packed);
        let mut looted = weighted(armed_config(vec![]));
        looted.enemy.sight_range = 0.5;
        looted.enemy.patrol_speed = 0.0;
        looted.enemy_remains = Remains {
            carried: vec![rag(), smg()],
            ..Remains::default()
        };
        let mut at_a_body = looting_sim(looted);

        let (pack_before, body_before) = (sim.load_kg(), at_a_body.load_kg());
        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(1),
            }),
            DT,
        );
        at_a_body.tick(
            &asking(InventoryCommand::Equip {
                from: Source::BodyCarried(1),
            }),
            DT,
        );

        assert!(
            sim.loadout().weapon(WeaponSlot::Secondary).is_some(),
            "the pack weapon was equipped"
        );
        assert!(
            at_a_body.loadout().weapon(WeaponSlot::Secondary).is_some(),
            "the body weapon was equipped"
        );
        assert!(
            (sim.load_kg() - pack_before).abs() < 1e-4,
            "{} vs {pack_before}",
            sim.load_kg()
        );
        assert!(
            (at_a_body.load_kg() - body_before - 2.5).abs() < 1e-4,
            "{} vs {body_before} + the 2 kg SMG and its 0.5 kg magazine",
            at_a_body.load_kg()
        );
    }

    #[test]
    fn a_key_reload_with_the_pistol_in_hand_takes_a_pistol_magazine_and_its_own_charge_time() {
        let mut config = armed_config(vec![
            a_magazine("rifle_spare", "test", "test", 30),
            a_magazine("pistol_spare", "test_pistol", "test", 15),
        ]);
        config.loadout =
            config
                .loadout
                .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 0));
        for (item, charge) in [("test_rifle", 7), ("test_pistol", 3)] {
            config
                .weapons
                .get_mut(&ItemId::new(item))
                .expect("a defined weapon")
                .charge_ticks = charge;
        }
        let mut sim = armed_sim(config);
        let mut script = vec![
            switching(WeaponSlot::Sidearm),
            idle(),
            idle(),
            idle(),
            idle(),
        ];
        script.push(reload());
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::ReloadDone),
            [14],
            "6 reload + the pistol's 3 charge ticks from tick 5, not the rifle's 7: {ticks:?}"
        );
        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Sidearm)
                .map(|pistol| pistol.magazine().unwrap().item().clone()),
            Some(ItemId::new("pistol_spare"))
        );
        assert_eq!(
            sim.rig()
                .magazines()
                .map(|magazine| magazine.item().clone())
                .collect::<Vec<_>>(),
            [ItemId::new("rifle_spare")],
            "the rifle's magazine stayed in the rig"
        );
    }

    #[test]
    fn the_weapon_in_hand_is_named_by_its_own_item() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        let rifle = sim.held_weapon_name().to_owned();
        sim.tick(&switching(WeaponSlot::Sidearm), DT);
        let pistol = sim.held_weapon_name().to_owned();

        assert_eq!(
            (rifle.as_str(), pistol.as_str()),
            ("test_rifle", "test_pistol")
        );
    }

    #[test]
    fn switching_does_not_end_a_running_round_load() {
        let setup = || {
            let mut config = pistol_worn(vec![]);
            config.loadout = config.loadout.with_inventory(vec![
                pistol_twelve_deep("pistol_mag"),
                ammo_box("round_pistol", 20),
            ]);
            armed_sim(config)
        };
        let (mut switched, mut control) = (setup(), setup());

        switched.tick(&loading(Source::Inventory(0), 1), DT);
        control.tick(&loading(Source::Inventory(0), 1), DT);
        switched.tick(&switching(WeaponSlot::Sidearm), DT);
        control.tick(&idle(), DT);
        idle_for(&mut switched, 4 * L);
        idle_for(&mut control, 4 * L);
        let midway = magazine_at(&switched, 0).rounds();
        idle_for(&mut switched, 12 * L);

        assert_eq!(switched.loadout().held_slot(), WeaponSlot::Sidearm);
        assert!(
            midway >= 3,
            "the load kept going through the switch: {midway}"
        );
        assert_eq!(midway, magazine_at(&control, 0).rounds());
        assert_eq!(magazine_at(&switched, 0).rounds(), 12, "the load finished");
        assert_eq!(boxed_in(&switched, 1), Some(8));
    }

    #[test]
    fn a_switch_during_a_cooldown_starts_the_draw_and_the_old_cooldown_adds_nothing() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![pull(), switching_and_pulling(WeaponSlot::Sidearm)];
        script.extend([pull(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 5, 7], "{ticks:?}");
        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [5],
            "the pistol is drawn 4 ticks after the press"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            8,
            "the rifle fired once"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Sidearm),
            2,
            "the pistol fired twice"
        );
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

    use crate::test_support::{TEST_BOX_SIZE, empty_mag, with_giveable_defs};
    use std::num::NonZeroU32;

    fn giving_sim(inventory: Vec<Item>) -> SearchlightSim {
        let mut config = with_giveable_defs(test_config(rifle_with(10), vec![]));
        config.loadout = config.loadout.with_inventory(inventory);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn count_of(count: u32) -> NonZeroU32 {
        NonZeroU32::new(count).expect("a test count is positive")
    }

    #[test]
    fn a_given_magazine_holds_no_rounds() {
        let mut sim = giving_sim(vec![]);

        sim.give(&ItemId::new("test_mag"), count_of(1));

        let inventory = sim.loadout().inventory();
        assert_eq!(inventory.len(), 1);
        let Item::Magazine(magazine) = &inventory[0] else {
            panic!("a magazine spawner gives a magazine: {inventory:?}");
        };
        assert_eq!(magazine.rounds(), 0);
        assert_eq!(magazine.capacity(), 30);
        assert_eq!(magazine.item(), &ItemId::new("test_mag"));
        assert_eq!(inventory, [Item::Magazine(empty_mag())]);
    }

    #[test]
    fn a_given_round_box_holds_box_size_rounds() {
        let mut sim = giving_sim(vec![]);

        sim.give(&ItemId::new("test_round_ap"), count_of(1));

        let inventory = sim.loadout().inventory();
        let [Item::AmmoBox(full)] = inventory else {
            panic!("a round spawner gives one box: {inventory:?}");
        };
        assert_eq!(full.count(), 15);
        assert_eq!(full.round(), &ItemId::new("test_round_ap"));
        assert_eq!(inventory, [crate::test_support::full_ap_box()]);
    }

    #[test]
    fn a_given_count_counts_items_not_rounds() {
        let mut sim = giving_sim(vec![]);

        sim.give(&ItemId::new("test_mag"), count_of(3));
        sim.give(&ItemId::new("test_round"), count_of(2));
        sim.give(&ItemId::new("bandage"), count_of(2));

        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Magazine(empty_mag()),
                Item::Magazine(empty_mag()),
                Item::Magazine(empty_mag()),
                ammo_box("test_round", TEST_BOX_SIZE),
                ammo_box("test_round", TEST_BOX_SIZE),
                Item::Other(ItemId::new("bandage")),
                Item::Other(ItemId::new("bandage")),
            ]
        );
    }

    const BURST: usize = 5;

    /// The test tuning with the rifle's 6-tick cooldown and shipped legs, and nothing but a
    /// burst's own fire spread opening the cone: no kick lifts the view and the muzzle sits on
    /// the eye axis, so a round's heading is the shot's scatter.
    fn stance_config() -> SimConfig {
        let mut config = prone_config();
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = 6;
        config.accuracy.kick_per_shot = 0.0;
        config
    }

    fn settled_in(stance: Posture, config: SimConfig) -> SearchlightSim {
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        match stance {
            Posture::Standing => {}
            Posture::Crouched => {
                sim.tick(&crouch_press(), DT);
                hold(&mut sim, &idle(), CROUCH_TICKS + SETTLE_TICKS);
            }
            Posture::Prone => {
                sim.tick(&prone_press(), DT);
                hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
            }
        }
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (engine_stance(stance), engine_stance(stance)),
            "the player never came to rest {stance:?}"
        );
        sim
    }

    /// One shot: the spread the crosshair showed as it left, and its heading as `(x, y)`
    /// tangents off the view direction (+Z).
    #[derive(Debug)]
    struct StanceShot {
        shown: f32,
        offset: (f32, f32),
    }

    impl StanceShot {
        fn reach(&self) -> f32 {
            self.offset.0.hypot(self.offset.1)
        }
    }

    /// Holds the trigger until `count` rounds have left.
    fn stance_burst(sim: &mut SearchlightSim, count: usize) -> Vec<StanceShot> {
        let held = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let shown = sim.player_spread();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                shots.push(StanceShot {
                    shown,
                    offset: (velocity.x / velocity.z, velocity.y / velocity.z),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the burst ran out of ticks");
        shots
    }

    fn group_rms(shots: &[StanceShot]) -> f32 {
        let sum: f32 = shots.iter().map(|shot| shot.reach().powi(2)).sum();
        (sum / shots.len() as f32).sqrt()
    }

    fn assert_groups_tighter(tighter: &[StanceShot], looser: &[StanceShot]) {
        assert_eq!(tighter.len(), looser.len());
        assert!(
            group_rms(looser) > 0.0,
            "the looser burst did not scatter: {looser:?}"
        );
        assert!(
            group_rms(tighter) < group_rms(looser),
            "rms {} is not under {}",
            group_rms(tighter),
            group_rms(looser)
        );
        assert_eq!(tighter[0].offset, (0.0, 0.0), "the first shot is exact");
        for (index, (tight, loose)) in tighter.iter().zip(looser).enumerate().skip(1) {
            assert!(
                tight.reach() < loose.reach(),
                "shot {index}: {} is not inside {}",
                tight.reach(),
                loose.reach()
            );
        }
    }

    #[test]
    fn the_same_burst_groups_tighter_crouched_than_standing() {
        let config = stance_config();
        let scale = config.accuracy.crouched_cone_scale;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut crouched = settled_in(Posture::Crouched, config);

        let upright = stance_burst(&mut standing, BURST);
        let low = stance_burst(&mut crouched, BURST);

        assert_groups_tighter(&low, &upright);
        let ratio = group_rms(&low) / group_rms(&upright);
        assert!(
            (ratio - scale).abs() < 0.05,
            "the group is {ratio} of the standing one, not the {scale} scale"
        );
    }

    #[test]
    fn a_given_item_goes_after_what_is_carried_and_leaves_the_rest_as_it_was() {
        let carried = vec![
            Item::Other(ItemId::new("ballast")),
            ammo_box("test_round", 7),
        ];
        let mut sim = giving_sim(carried.clone());
        let rifle = sim.loadout().rifle().clone();

        sim.give(&ItemId::new("test_round"), count_of(1));

        let mut expected = carried;
        expected.push(ammo_box("test_round", TEST_BOX_SIZE));
        assert_eq!(sim.loadout().inventory(), expected);
        assert_eq!(sim.loadout().rifle(), &rifle);
    }

    #[test]
    fn giving_reports_the_item_and_count_once() {
        let mut sim = giving_sim(vec![]);
        sim.drain_feedback();

        sim.give(&ItemId::new("test_round"), count_of(2));

        assert_eq!(
            sim.drain_feedback(),
            [Feedback::Given {
                item: ItemId::new("test_round"),
                count: count_of(2),
            }]
        );
    }

    #[test]
    fn the_same_burst_groups_tighter_prone_than_crouched() {
        let config = stance_config();
        let scale = config.accuracy.prone_cone_scale / config.accuracy.crouched_cone_scale;
        let mut crouched = settled_in(Posture::Crouched, config.clone());
        let mut prone = settled_in(Posture::Prone, config);

        let low = stance_burst(&mut crouched, BURST);
        let lying = stance_burst(&mut prone, BURST);

        assert_groups_tighter(&lying, &low);
        let ratio = group_rms(&lying) / group_rms(&low);
        assert!(
            (ratio - scale).abs() < 0.05,
            "the group is {ratio} of the crouched one, not the {scale} scale"
        );
    }

    #[test]
    fn a_crouched_burst_shows_a_smaller_crosshair_gap() {
        let config = stance_config();
        let scale = config.accuracy.crouched_cone_scale;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut crouched = settled_in(Posture::Crouched, config);

        let upright = stance_burst(&mut standing, BURST);
        let low = stance_burst(&mut crouched, BURST);

        let upright_gap = standing.player_spread();
        let low_gap = crouched.player_spread();
        assert!(upright_gap > 0.0, "the burst opened no gap");
        assert!(
            low_gap < upright_gap,
            "crouched gap {low_gap} is not under standing {upright_gap}"
        );
        assert!(
            (low_gap - upright_gap * scale).abs() < 1e-6,
            "crouched gap {low_gap} is not {scale} of {upright_gap}"
        );
        for (index, (tight, loose)) in low.iter().zip(&upright).enumerate().skip(1) {
            assert!(
                tight.shown < loose.shown,
                "shot {index}: showed {} not under {}",
                tight.shown,
                loose.shown
            );
        }
    }

    #[test]
    fn a_settled_shot_is_exact_in_every_stance() {
        for stance in [Posture::Standing, Posture::Crouched, Posture::Prone] {
            let mut sim = settled_in(stance, stance_config());

            let rested = sim.player_spread();
            let shot = stance_burst(&mut sim, 1);

            assert_eq!(rested, 0.0, "{stance:?}: a gap at rest");
            assert_eq!(shot[0].shown, 0.0, "{stance:?}: a gap as the shot left");
            assert_eq!(shot[0].offset, (0.0, 0.0), "{stance:?}: the shot strayed");
        }
    }

    #[test]
    fn the_cone_tightens_only_once_the_stance_has_settled() {
        let mut config = stance_config();
        // Nothing falls over the leg, so the cone only changes with the stance.
        config.accuracy.settle_seconds = 1000.0;
        let tuning = config.accuracy;
        // (the row, the stance it starts in, the press, the scale from each tick on: the first
        // entry is the scale at rest, each later one starts on the tick a leg settles)
        let rows = [
            (
                "crouching down",
                Posture::Standing,
                crouch_press(),
                vec![
                    (1, tuning.standing_cone_scale),
                    (CROUCH_TICKS, tuning.crouched_cone_scale),
                ],
            ),
            (
                "standing up",
                Posture::Crouched,
                crouch_press(),
                vec![
                    (1, tuning.crouched_cone_scale),
                    (CROUCH_TICKS, tuning.standing_cone_scale),
                ],
            ),
            (
                "crouched to prone",
                Posture::Crouched,
                prone_press(),
                vec![
                    (1, tuning.crouched_cone_scale),
                    (PRONE_TICKS, tuning.prone_cone_scale),
                ],
            ),
            (
                "standing to prone",
                Posture::Standing,
                prone_press(),
                vec![
                    (1, tuning.standing_cone_scale),
                    (CROUCH_TICKS, tuning.crouched_cone_scale),
                    (CROUCH_TICKS + PRONE_TICKS, tuning.prone_cone_scale),
                ],
            ),
        ];
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        for (row, start, press, scales) in rows {
            let scale_at = |tick: usize| {
                scales
                    .iter()
                    .rev()
                    .find(|(from_tick, _)| *from_tick <= tick)
                    .map(|(_, scale)| *scale)
                    .expect("the first entry starts at tick 1")
            };
            let at_rest = scales[0].1;
            let last_settle = scales[scales.len() - 1].0;
            // The hands are busy through a leg, so the one shot comes after the last settles.
            let shot_ticks = [last_settle + 7];
            let mut moving = settled_in(start, config.clone());
            let mut staying = settled_in(start, config.clone());
            stance_burst(&mut moving, 3);
            stance_burst(&mut staying, 3);
            hold(&mut moving, &idle(), 10);
            hold(&mut staying, &idle(), 10);
            assert!(
                staying.player_spread() > 0.0,
                "{row}: the burst opened no cone"
            );

            moving.tick(&press, DT);
            staying.tick(&idle(), DT);
            for tick in 1..=last_settle + 8 {
                if tick > 1 {
                    let command = if shot_ticks.contains(&tick) {
                        &fire
                    } else {
                        &idle()
                    };
                    moving.tick(command, DT);
                    staying.tick(command, DT);
                }

                let scale = scale_at(tick);
                let cone = staying.player_spread() / at_rest;
                assert!(
                    (moving.player_spread() - cone * scale).abs() < 1e-6,
                    "{row}, tick {tick}: the gap is {}, expected {}",
                    moving.player_spread(),
                    cone * scale
                );
                if shot_ticks.contains(&tick) {
                    let (moved, stayed) = (
                        newest_round_reach(&mut moving),
                        newest_round_reach(&mut staying),
                    );
                    assert!(
                        stayed > 0.0,
                        "{row}, tick {tick}: the control shot was exact"
                    );
                    assert!(
                        (moved / stayed - scale / at_rest).abs() < 0.02,
                        "{row}, tick {tick}: the shot strayed {moved} against {stayed}, \
                         not {} of it",
                        scale / at_rest
                    );
                }
            }
        }
    }

    /// How far the round that left this tick leaves the view direction, as a tangent.
    fn newest_round_reach(sim: &mut SearchlightSim) -> f32 {
        assert!(
            sim.drain_feedback().contains(&Feedback::Fired),
            "no round left this tick"
        );
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        (velocity.x / velocity.z).hypot(velocity.y / velocity.z)
    }

    /// A sim and an identical control that never moves, both from a rest in `start` with a burst
    /// fired and the cooldown run out, on a tuning where nothing settles over a test's length.
    fn moving_and_staying(start: Posture) -> (SearchlightSim, SearchlightSim) {
        let mut config = stance_config();
        config.accuracy.settle_seconds = 1000.0;
        let mut moving = settled_in(start, config.clone());
        let mut staying = settled_in(start, config);
        for sim in [&mut moving, &mut staying] {
            stance_burst(sim, 3);
            hold(sim, &idle(), 10);
        }
        assert!(staying.player_spread() > 0.0, "the burst opened no cone");
        (moving, staying)
    }

    #[test]
    fn reversing_a_leg_mid_way_keeps_the_last_settled_cone_until_the_new_leg_settles() {
        let (mut moving, mut staying) = moving_and_staying(Posture::Standing);
        let tuning = stance_config().accuracy;
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        // Crouch down at tick 1, turn back up at tick 10, crouch again at tick 14: the legs
        // settle crouched at tick 26.
        let presses = [1, 10, 14];
        // The hands are busy through a leg, so the one shot comes after the legs settle.
        let shots = [30];
        let settled_tick = 26;

        for tick in 1..=31 {
            let command = if presses.contains(&tick) {
                crouch_press()
            } else if shots.contains(&tick) {
                fire
            } else {
                idle()
            };
            moving.tick(&command, DT);
            staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

            let scale = if tick < settled_tick {
                tuning.standing_cone_scale
            } else {
                tuning.crouched_cone_scale
            };
            let cone = staying.player_spread() / tuning.standing_cone_scale;
            assert!(
                (moving.player_spread() - cone * scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {}",
                moving.player_spread(),
                cone * scale
            );
            if shots.contains(&tick) {
                let (moved, stayed) = (
                    newest_round_reach(&mut moving),
                    newest_round_reach(&mut staying),
                );
                assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
                assert!(
                    (moved / stayed - scale).abs() < 0.02,
                    "tick {tick}: the shot strayed {moved} against {stayed}, not {scale} of it"
                );
            }
        }
        let state = moving.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "the legs had not settled crouched"
        );
    }

    #[test]
    fn turning_back_from_a_prone_leg_keeps_the_crouched_cone_throughout() {
        let (mut moving, mut staying) = moving_and_staying(Posture::Crouched);
        let tuning = stance_config().accuracy;
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        // Lie down at tick 1, turn back to crouched at tick 20, back and settled by tick 41.
        // The hands are busy through a leg, so the one shot comes after the body settles.
        let shots = [50];
        let mut turned = false;

        for tick in 1..=60 {
            let command = match tick {
                1 => prone_press(),
                20 => crouch_press(),
                _ if shots.contains(&tick) => fire,
                _ => idle(),
            };
            moving.tick(&command, DT);
            staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

            turned |= moving.player().from == moho_physics::Stance::Prone;
            if tick >= 20 {
                assert_ne!(
                    moving.player().stance,
                    moho_physics::Stance::Prone,
                    "tick {tick}: the leg back to crouched never began"
                );
            }
            let cone = staying.player_spread() / tuning.crouched_cone_scale;
            assert!(
                (moving.player_spread() - cone * tuning.crouched_cone_scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {}",
                moving.player_spread(),
                staying.player_spread()
            );
            if shots.contains(&tick) {
                let (moved, stayed) = (
                    newest_round_reach(&mut moving),
                    newest_round_reach(&mut staying),
                );
                assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
                assert!(
                    (moved / stayed - 1.0).abs() < 0.02,
                    "tick {tick}: the shot strayed {moved} against {stayed}"
                );
            }
        }
        assert!(turned, "the prone leg never ran before it was turned back");
    }

    #[test]
    fn a_prone_press_held_back_in_the_air_keeps_the_crouched_cone_until_the_prone_leg_ends() {
        let config = stance_config();
        let tuning = config.accuracy;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::new(0.0, 10.0, 0.0), &[], config);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + 2);
        assert!(
            !sim.player().grounded,
            "the player landed before the test began"
        );
        let mut held_back = 0;
        let mut lay_down = false;

        sim.tick(&prone_press(), DT);
        for tick in 1..=300 {
            let state = sim.player();
            let lying = state.stance == moho_physics::Stance::Prone
                && state.from == moho_physics::Stance::Prone;
            lay_down |= lying;
            if !state.grounded && state.stance == moho_physics::Stance::Crouch {
                held_back += 1;
            }
            let scale = if lying {
                tuning.prone_cone_scale
            } else {
                tuning.crouched_cone_scale
            };
            let cone = sim.accuracy.spread(Posture::Standing, &tuning);
            assert!(
                (sim.player_spread() - cone * scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {} of {cone} ({state:?})",
                sim.player_spread(),
                scale
            );
            sim.tick(&idle(), DT);
        }

        assert!(
            held_back > 5,
            "the press was held back for {held_back} ticks"
        );
        assert!(lay_down, "the player never lay down");
    }

    #[test]
    fn a_prone_cone_is_the_capped_cone_scaled_not_the_cap() {
        let mut config = stance_config();
        config.accuracy.settle_seconds = 1000.0;
        config.accuracy.per_shot = 0.03;
        config.accuracy.fire_cap = 0.05;
        config.accuracy.total_cap = 0.04;
        let tuning = config.accuracy;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut prone = settled_in(Posture::Prone, config);

        let upright = stance_burst(&mut standing, BURST);
        let lying = stance_burst(&mut prone, BURST);

        assert!(
            (standing.player_spread() - tuning.total_cap).abs() < 1e-5,
            "the standing cone {} is not at the cap",
            standing.player_spread()
        );
        let capped = tuning.total_cap * tuning.prone_cone_scale;
        assert!(
            (prone.player_spread() - capped).abs() < 1e-5,
            "the prone cone {} is not the cap times the scale, {capped}",
            prone.player_spread()
        );
        for (index, shot) in lying.iter().enumerate() {
            assert!(
                shot.shown <= capped + 1e-5,
                "shot {index} showed {} past {capped}",
                shot.shown
            );
            assert!(
                shot.reach() <= capped.tan() * 1.001,
                "shot {index} left the cone: {}",
                shot.reach()
            );
        }
        assert!(
            upright
                .iter()
                .any(|shot| shot.reach() > capped.tan() * 1.001)
        );
    }
}

#[cfg(test)]
mod dummy_pose_tests {

    use super::*;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_hit, test_config};

    #[test]
    fn a_dummy_still_takes_hits_where_it_stood_after_many_ticks() {
        let torso = SurfaceTag::Part {
            target: 0,
            part: BodyPart::Torso,
        };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == torso.into())
            .expect("a torso volume");
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );
        for _ in 0..600 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        run_until_hit(
            &mut sim,
            &SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            },
        );

        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 70);
    }
}

#[cfg(test)]
mod adversarial_tests {
    use moho_physics::{CharacterCommand, PITCH_LIMIT, first_person_view};

    use super::*;
    use crate::test_support::{
        DT, flat_floor, mag, rifle_from, run_until_hit, run_until_settled, test_config,
    };

    fn rifle_with(rounds: u32) -> Firearm {
        rifle_from(mag(30, rounds))
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn pull() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn reload() -> SearchlightCommand {
        SearchlightCommand {
            reload: true,
            ..SearchlightCommand::default()
        }
    }

    fn volume_of(target: u16, part: BodyPart) -> HitVolume {
        let tag = SurfaceTag::Part { target, part };
        dummy_hit_volumes(target)
            .into_iter()
            .find(|v| v.tag == tag.into())
            .expect("a volume per part")
    }

    fn run(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Vec<Feedback>> {
        script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                sim.drain_feedback()
            })
            .collect()
    }

    #[test]
    fn a_shot_at_the_second_dummys_head_damages_only_that_dummy() {
        let head = volume_of(1, BodyPart::Head);
        let mut config = test_config(rifle_with(5), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, head.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(3.0, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, 8.0), Vec3::new(3.0, 0.0, 8.0)],
            config,
        );

        let feedback = run_until_hit(&mut sim, &pull());

        let hits: Vec<_> = feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::Hit { target, part, .. } => Some((*target, *part)),
                _ => None,
            })
            .collect();
        assert_eq!(hits, [(1, BodyPart::Head)], "{feedback:?}");
        let untouched = sim.dummy_body(0).expect("dummy 0 exists");
        assert_eq!(untouched.health(), 100);
        assert_eq!(untouched.status(BodyPart::Head), Some(50));
        let struck = sim.dummy_body(1).expect("dummy 1 exists");
        assert_eq!(struck.health(), 70);
        assert_eq!(struck.status(BodyPart::Head), Some(20));
    }

    #[test]
    fn extreme_target_numbers_round_trip_and_never_collide() {
        let parts = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftArm,
            BodyPart::RightArm,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ];
        let mut seen = std::collections::HashMap::new();
        seen.insert(
            moho_physics::HitTag::from(SurfaceTag::World),
            SurfaceTag::World,
        );
        for target in [0, 1, u16::MAX - 1, u16::MAX] {
            for part in parts {
                let tag = SurfaceTag::Part { target, part };

                let engine = moho_physics::HitTag::from(tag);

                assert_eq!(SurfaceTag::try_from(engine), Ok(tag));
                let previous = seen.insert(engine, tag);
                assert_eq!(previous, None, "{tag:?} collides with {previous:?}");
            }
        }
    }

    #[test]
    fn pitch_extremes_keep_the_shot_finite_and_a_downward_shot_strikes_the_floor() {
        for pitch_delta in [-10.0_f32, 10.0] {
            let mut sim = SearchlightSim::new(
                flat_floor(),
                Vec3::ZERO,
                &[],
                test_config(rifle_with(5), vec![]),
            );
            let look = SearchlightCommand {
                movement: CharacterCommand {
                    pitch_delta,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            };

            sim.tick(&look, DT);

            let state = sim.player();
            assert_eq!(state.pitch.abs(), PITCH_LIMIT);
            let view = first_person_view(&state, &state, 1.0, (0.0, 0.0));
            assert!(view.eye.is_finite() && view.forward.is_finite(), "{view:?}");
            assert!((view.forward.length() - 1.0).abs() < 1e-3);
            let strike = resolve_shot(
                &flat_floor(),
                ShotRay {
                    origin: view.eye,
                    direction: view.forward,
                    range: 100.0,
                    ignore: None,
                },
            );
            if pitch_delta < 0.0 {
                let strike = strike.expect("a downward shot reaches the floor");
                assert_eq!(strike.tag, SurfaceTag::World);
                assert!(strike.point.is_finite() && strike.point.y.abs() < 1e-3);
            } else {
                assert!(strike.is_none(), "{strike:?}");
            }
            let feedback = run_until_settled(&mut sim, &pull());
            if pitch_delta < 0.0 {
                assert!(
                    matches!(feedback[..], [Feedback::Fired, Feedback::Impact { .. }]),
                    "{feedback:?}"
                );
            } else {
                assert_eq!(feedback, [Feedback::Fired]);
            }
        }
    }

    #[test]
    fn a_reload_begun_in_a_cooldown_blocks_pulls_until_it_ends_and_leaves_no_cooldown() {
        for cooldown_ticks in [3, 30] {
            let mut config = test_config(rifle_with(1), vec![mag(30, 30)]);
            config.cooldown_ticks = cooldown_ticks;
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
            let mut script = vec![pull(), reload()];
            script.extend([pull(); 9]);
            script.push(pull());
            script.push(pull());

            let ticks = run(&mut sim, &script);

            for (i, fb) in ticks.iter().enumerate().take(11).skip(1) {
                assert!(
                    !fb.contains(&Feedback::Fired) && !fb.contains(&Feedback::Dry),
                    "cooldown {cooldown_ticks}: tick {i} acted during the reload: {fb:?}"
                );
            }
            assert_eq!(ticks[0], [Feedback::Fired]);
            assert_eq!(ticks[11], [Feedback::ReloadDone, Feedback::Fired]);
            assert_eq!(
                ticks[12],
                [],
                "the ordinary cooldown still applies after a shot"
            );
        }
    }

    #[test]
    fn a_check_pressed_with_a_pull_and_a_reload_starts_nothing_because_of_the_shot_cooldown() {
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(10), vec![mag(30, 30)]),
        );
        let all = SearchlightCommand {
            fire: true,
            reload: true,
            check: true,
            ..idle()
        };

        let ticks = run(
            &mut sim,
            &[
                all,
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
                idle(),
            ],
        );

        assert_eq!(
            ticks[0],
            [Feedback::Fired],
            "the shot's cooldown and the reload it starts keep the check from starting"
        );
        assert!(ticks[1..10].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    }

    #[test]
    fn a_check_pressed_with_a_pull_starts_nothing_even_when_the_reload_is_instant() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.remove_ticks = 0;
        config.seat_ticks = 0;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let all = SearchlightCommand {
            fire: true,
            reload: true,
            check: true,
            ..idle()
        };

        let mut script = vec![all];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[0], vec![Feedback::Fired, Feedback::ReloadDone]);
        assert!(
            ticks[1..].iter().all(Vec::is_empty),
            "the shot's cooldown kept the check from starting: {ticks:?}"
        );
    }

    #[test]
    fn a_dead_dummy_keeps_reporting_hits_with_health_at_zero() {
        let torso = volume_of(0, BodyPart::Torso);
        let mut config = test_config(rifle_with(20), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, torso.offset.y);
        config.cooldown_ticks = 0;
        // This test is about a dead dummy's hit reports; a kick would lift shots off it.
        config.accuracy.kick_per_shot = 0.0;
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(torso.offset.x, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );

        let mut script = vec![pull(); 7];
        script.push(idle());
        let ticks = run(&mut sim, &script);

        let hits = ticks
            .iter()
            .flatten()
            .filter(|fb| {
                matches!(
                    fb,
                    Feedback::Hit {
                        target: 0,
                        part: BodyPart::Torso,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(hits, 7, "{ticks:?}");
        let body = sim.dummy_body(0).expect("dummy 0 exists");
        assert_eq!(body.health(), 0);
        assert!(body.is_dead());
    }

    #[test]
    fn a_second_reload_request_neither_restarts_nor_extends_the_reload() {
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(10), vec![mag(30, 30), mag(30, 20)]),
        );
        let mut script = vec![reload(), idle(), idle(), idle(), reload()];
        script.extend([reload(), idle()].iter().cycle().take(5).copied());
        script.extend([idle(); 6]);

        let ticks = run(&mut sim, &script);

        let done: Vec<usize> = ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(done, [10], "{ticks:?}");
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().magazines().count(), 1);
        assert_eq!(sim.rig().free_slots(), 1);
        assert_eq!(
            sim.loadout().inventory(),
            [searchlight_rules::Item::Magazine(mag(30, 9))],
            "one reload ran: the ejected magazine is in the inventory once"
        );
    }
}

#[cfg(test)]
mod hit_volume_and_cooldown_tests {
    use moho_physics::HitTag;

    use super::*;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_settled, test_config};

    fn offset_of(volumes: &[HitVolume; 6], part: BodyPart) -> Vec3 {
        let tag = HitTag::from(SurfaceTag::Part { target: 4, part });
        volumes
            .iter()
            .find(|v| v.tag == tag)
            .expect("every part has a volume")
            .offset
    }

    #[test]
    fn dummy_volumes_put_left_parts_on_plus_x_right_on_minus_x_and_legs_below_the_torso() {
        let volumes = dummy_hit_volumes(4);

        let offsets = [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftArm,
            BodyPart::RightArm,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ]
        .map(|part| offset_of(&volumes, part).to_array());

        assert_eq!(
            offsets,
            [
                [0.0, 0.72, 0.0],
                [0.0, 0.25, 0.0],
                [0.3, 0.25, 0.0],
                [-0.3, 0.25, 0.0],
                [0.12, -0.5075, 0.0],
                [-0.12, -0.5075, 0.0],
            ]
        );
    }

    /// Ticks that fired when the trigger is pulled on each of `ticks` consecutive ticks.
    fn fired_ticks(cooldown_ticks: u32, ticks: usize) -> Vec<usize> {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.cooldown_ticks = cooldown_ticks;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let pull = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        (0..ticks)
            .filter(|_| {
                sim.tick(&pull, DT);
                sim.drain_feedback().contains(&Feedback::Fired)
            })
            .collect()
    }

    #[test]
    fn the_next_pull_is_accepted_exactly_cooldown_ticks_after_a_shot() {
        assert_eq!(fired_ticks(0, 4), [0, 1, 2, 3]);
        assert_eq!(fired_ticks(1, 4), [0, 1, 2, 3]);
        assert_eq!(fired_ticks(2, 6), [0, 2, 4]);
        assert_eq!(fired_ticks(3, 7), [0, 3, 6]);
    }

    #[test]
    fn a_held_trigger_on_a_weapon_the_config_does_not_define_fires_once() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.cooldown_ticks = 2;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        let fired: Vec<usize> = (0..10)
            .filter(|&tick| {
                let command = SearchlightCommand {
                    fire: tick == 0,
                    fire_held: true,
                    ..SearchlightCommand::default()
                };
                sim.tick(&command, DT);
                sim.drain_feedback().contains(&Feedback::Fired)
            })
            .collect();

        assert_eq!(fired, [0], "5 cooldowns held fire one round");
    }

    /// Whether a level shot at a dummy `distance` ahead, from `eye_height` and sideways
    /// offset `x`, reports a hit.
    fn level_shot_hits(eye_height: f32, x: f32, distance: f32) -> bool {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, eye_height);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::new(x, 0.0, 0.0),
            &[Vec3::new(0.0, 0.0, distance)],
            config,
        );
        let pull = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        run_until_settled(&mut sim, &pull)
            .iter()
            .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
    }

    #[test]
    fn a_level_shot_from_the_shipped_eye_height_hits_the_dummy() {
        let hit = level_shot_hits(0.7, 0.0, 4.0);

        assert!(hit);
    }

    #[test]
    fn a_level_shot_hits_at_every_height_between_the_dummys_feet_and_crown() {
        let volumes = dummy_hit_volumes(0);
        let bottom = volumes
            .iter()
            .map(|v| v.offset.y - v.half_extents.y)
            .fold(f32::INFINITY, f32::min);
        let top = volumes
            .iter()
            .map(|v| v.offset.y + v.half_extents.y)
            .fold(f32::NEG_INFINITY, f32::max);
        // Sideways 0.1 is inside the head, torso and both legs, so only vertical gaps can miss.
        let x = 0.1;
        // The exact bottom and top planes are grazing rays, so start and stop one step inside.
        let steps = ((top - bottom) / 0.01).floor() as i32;

        let misses: Vec<f32> = (1..steps)
            .map(|step| bottom + step as f32 * 0.01)
            .filter(|&eye| !level_shot_hits(eye, x, 5.0))
            .collect();

        assert!(
            misses.is_empty(),
            "level shots passed through at {misses:?}"
        );
    }

    #[test]
    fn eye_height_reports_the_configured_height() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.character_body.standing.eye_height = 1.6;

        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        assert_eq!(sim.eye_height(), 1.6);
    }
}

#[cfg(test)]
mod enemy_tests {
    use std::f32::consts::FRAC_PI_2;
    use std::path::PathBuf;

    use moho_physics::CharacterCommand;

    use super::*;
    use crate::arena;
    use crate::test_support::{
        DT, arena_with, mag, rifle_from, run_until_hit, run_until_settled, set_round_damage,
        test_config,
    };

    /// Height of the head volume's centre above the capsule centre: a level shot from here
    /// strikes a standing body's head.
    const HEAD_HEIGHT: f32 = 0.72;
    /// Head status of every body in these tests (see `test_profile`): two 30-damage hits kill.
    const PLAYER_ONE_SHOT: u32 = 60;

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, HEAD_HEIGHT);
        config
    }

    fn sturdy(mut config: SimConfig) -> SimConfig {
        config.body = BodyProfile {
            max_health: 1_000_000,
            head_status: 1_000_000,
            arm_status: 1_000_000,
            leg_status: 1_000_000,
        };
        config
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn pull() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn restart() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    /// `len` ticks of nothing, with a trigger pull on each tick in `pulls`.
    fn script(len: usize, pulls: &[usize]) -> Vec<SearchlightCommand> {
        (0..len)
            .map(|tick| {
                if pulls.contains(&tick) {
                    pull()
                } else {
                    idle()
                }
            })
            .collect()
    }

    fn run(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Vec<Feedback>> {
        script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                sim.drain_feedback()
            })
            .collect()
    }

    fn ticks_where(ticks: &[Vec<Feedback>], matches: impl Fn(&Feedback) -> bool) -> Vec<usize> {
        ticks
            .iter()
            .enumerate()
            .filter(|(_, feedback)| feedback.iter().any(&matches))
            .map(|(tick, _)| tick)
            .collect()
    }

    fn count(ticks: &[Vec<Feedback>], matches: impl Fn(&Feedback) -> bool) -> usize {
        ticks.iter().flatten().filter(|fb| matches(fb)).count()
    }

    fn enemy_fired(feedback: &Feedback) -> bool {
        matches!(feedback, Feedback::EnemyFired { .. })
    }

    fn player_hit(feedback: &Feedback) -> bool {
        matches!(feedback, Feedback::PlayerHit { .. })
    }

    fn player_died(feedback: &Feedback) -> bool {
        matches!(feedback, Feedback::PlayerDied)
    }

    fn hit_of(feedback: &Feedback) -> Option<(u16, BodyPart)> {
        match feedback {
            Feedback::Hit { target, part, .. } => Some((*target, *part)),
            _ => None,
        }
    }

    fn horizontal(a: Vec3, b: Vec3) -> f32 {
        Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
    }

    const ENEMY_SPAWN: Vec3 = Vec3::new(0.0, 0.0, 10.0);
    /// Between the enemy and the player, so the enemy spawns facing the player.
    const TOWARD_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 6.0);
    /// Far behind the enemy as seen from the player, so the enemy spawns facing away.
    const AWAY_FROM_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 40.0);

    /// The player at the origin facing +Z and one enemy ten metres ahead, facing the player.
    fn duel(boxes: &[(Vec3, Vec3)]) -> Arc<Arena> {
        arena_with(boxes, Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])
    }

    #[test]
    fn an_enemy_walks_a_full_lap_of_the_shipped_arena() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
        let (level, markers) = arena::load(&path).expect("the shipped arena loads");
        let mut arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");
        arena.enemy_spawns.truncate(1);
        let route = arena.route.clone();
        let mut config = config();
        // Too short to ever notice the player, so only the route moves the enemy.
        config.enemy.sight_range = 0.5;
        let speed = config.move_settings.max_speed * config.enemy.patrol_speed;
        let lap: f32 = route
            .iter()
            .zip(route.iter().cycle().skip(1))
            .map(|(a, b)| horizontal(*a, *b))
            .sum();
        let budget = (lap / speed * 60.0 * 2.0) as usize + 600;
        let mut sim = SearchlightSim::start(Arc::new(arena), config);
        let mut closest = vec![f32::MAX; route.len()];

        for _ in 0..budget {
            sim.tick(&idle(), DT);
            let at = sim
                .enemy_state(0)
                .expect("nothing hurts the enemy")
                .position;
            for (best, waypoint) in closest.iter_mut().zip(&route) {
                *best = best.min(horizontal(at, *waypoint));
            }
        }

        for (index, best) in closest.iter().enumerate() {
            assert!(
                *best < 1.0,
                "waypoint {} was never reached, closest {best} m",
                index + 1
            );
        }
    }

    #[test]
    fn a_patrolling_enemy_walks_around_cover_to_the_next_waypoint() {
        let first = Vec3::new(-10.0, 0.0, 0.0);
        let second = Vec3::new(10.0, 0.0, 0.0);
        let cover = (Vec3::new(-1.0, 0.0, -6.0), Vec3::new(1.0, 3.0, 6.0));
        let arena = arena_with(
            &[cover],
            Vec3::new(0.0, 0.0, 25.0),
            &[first],
            &[first, second],
        );
        let mut config = config();
        // Too short to ever notice the player, so only the route moves the enemy.
        config.enemy.sight_range = 0.5;
        let mut sim = SearchlightSim::start(arena, config);
        let mut closest = f32::MAX;

        for _ in 0..2400 {
            sim.tick(&idle(), DT);
            let at = sim
                .enemy_state(0)
                .expect("nothing hurts the enemy")
                .position;
            closest = closest.min(horizontal(at, second));
        }

        assert!(
            closest < 1.0,
            "the second waypoint was never reached, closest {closest} m"
        );
    }

    #[test]
    fn an_enemy_spawns_facing_its_nearest_waypoint_and_walks_to_it() {
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -10.0),
            &[ENEMY_SPAWN],
            &[Vec3::new(10.0, 0.0, 10.0), AWAY_FROM_PLAYER],
        );
        let mut sim = SearchlightSim::start(arena, config());

        let spawned = sim.enemy_state(0).expect("the enemy spawned");
        run(&mut sim, &script(30, &[]));

        let walked = sim.enemy_state(0).expect("the enemy is alive");
        assert!((spawned.yaw - FRAC_PI_2).abs() < 1e-3, "{spawned:?}");
        assert!(walked.position.x > 0.5, "{walked:?}");
        assert!((walked.position.z - 10.0).abs() < 0.2, "{walked:?}");
    }

    #[test]
    fn an_enemy_with_sight_fires_at_the_player() {
        let mut sim = SearchlightSim::start(duel(&[]), config());

        let ticks = run(&mut sim, &script(12, &[]));

        assert_eq!(ticks_where(&ticks, enemy_fired), [2, 6, 10]);
        assert_eq!(ticks_where(&ticks, player_hit), [2, 6, 10]);
        let Some(Feedback::PlayerHit { part, from }) =
            ticks[2].iter().find(|fb| player_hit(fb)).cloned()
        else {
            panic!("no hit on tick 2: {ticks:?}");
        };
        assert_eq!(part, BodyPart::Torso);
        assert!(horizontal(from, ENEMY_SPAWN) < 1.0, "{from:?}");
        assert_eq!(sim.player_body().health(), 70);
    }

    #[test]
    fn an_enemy_shot_reports_the_eye_it_fired_from() {
        let mut sim = SearchlightSim::start(duel(&[]), config());
        let mut reported = None;

        for _ in 0..12 {
            sim.tick(&idle(), DT);
            let eye = sim.enemy_state(0).expect("the enemy lives").eye_position();
            let from = sim.drain_feedback().into_iter().find_map(|fb| match fb {
                Feedback::EnemyFired { from, .. } => Some(from),
                _ => None,
            });
            if let Some(from) = from {
                reported = Some((from, eye));
                break;
            }
        }

        let (from, eye) = reported.expect("the enemy fires within 12 ticks");
        assert!(from.distance(eye) < 1e-3, "from {from:?}, eye {eye:?}");
    }

    #[test]
    fn an_enemy_beyond_its_sight_range_does_not_fire() {
        let fired_with_range = |sight_range: f32| {
            let mut config = config();
            config.enemy.sight_range = sight_range;
            let mut sim = SearchlightSim::start(duel(&[]), config);
            let ticks = run(&mut sim, &script(30, &[]));
            count(&ticks, enemy_fired)
        };

        let short = fired_with_range(9.0);
        let long = fired_with_range(11.0);

        assert_eq!(short, 0);
        assert!(long > 0);
    }

    #[test]
    fn an_enemy_behind_a_wall_does_not_damage_the_player() {
        let wall = (Vec3::new(-8.0, 0.0, 5.0), Vec3::new(8.0, 4.0, 5.5));
        let mut sim = SearchlightSim::start(duel(&[wall]), config());

        let ticks = run(&mut sim, &script(180, &[]));

        assert_eq!(count(&ticks, player_hit), 0);
        assert_eq!(count(&ticks, enemy_fired), 0);
        assert_eq!(sim.player_body().health(), 100);
    }

    #[test]
    fn an_enemy_hit_drains_the_players_health_and_the_struck_part() {
        let cases = [
            // part, head status, left leg status
            (BodyPart::Head, 40, 60),
            (BodyPart::Torso, 50, 60),
            (BodyPart::LeftLeg, 50, 50),
        ];
        for (part, head, left_leg) in cases {
            let mut config = config();
            config.enemy_aim_at = part;
            let mut sim = SearchlightSim::start(duel(&[]), config);

            let ticks = run(&mut sim, &script(3, &[]));

            let hits: Vec<_> = ticks.iter().flatten().filter(|fb| player_hit(fb)).collect();
            assert!(
                matches!(hits[..], [Feedback::PlayerHit { part: struck, .. }] if *struck == part),
                "{part:?}: {ticks:?}"
            );
            let body = sim.player_body();
            assert_eq!(body.health(), 90, "{part:?}");
            assert_eq!(body.status(BodyPart::Head), Some(head), "{part:?}");
            assert_eq!(body.status(BodyPart::LeftLeg), Some(left_leg), "{part:?}");
            assert_eq!(body.status(BodyPart::RightLeg), Some(60), "{part:?}");
            assert_eq!(body.status(BodyPart::LeftArm), Some(60), "{part:?}");
            assert_eq!(body.status(BodyPart::RightArm), Some(60), "{part:?}");
            assert_eq!(body.status(BodyPart::Torso), None, "{part:?}");
        }
    }

    #[test]
    fn an_enemy_hit_on_the_player_from_80_m_costs_the_same_as_one_from_10_m() {
        let health_after_the_first_hit = |distance: f32| {
            let spawn = Vec3::new(0.0, 0.0, distance);
            let toward = Vec3::new(0.0, 0.0, distance - 4.0);
            let arena = crate::test_support::arena_on(200.0, &[], Vec3::ZERO, &[spawn], &[toward]);
            let mut config = config();
            config.enemy.damage = 15;
            config.enemy.sight_range = 150.0;
            let mut sim = SearchlightSim::start(arena, config);
            for _ in 0..300 {
                sim.tick(&idle(), DT);
                if sim.drain_feedback().iter().any(player_hit) {
                    return sim.player_body().health();
                }
            }
            panic!("the enemy at {distance} m never hit the player");
        };

        let near = health_after_the_first_hit(10.0);
        let far = health_after_the_first_hit(80.0);

        assert_eq!(near, 85, "a 15-damage torso hit");
        assert_eq!(far, 85, "enemy damage is not scaled by distance");
    }

    #[test]
    fn enemy_shots_to_the_head_kill_a_player_with_health_left() {
        let mut config = config();
        config.enemy_aim_at = BodyPart::Head;
        let mut sim = SearchlightSim::start(duel(&[]), config);

        let ticks = run(&mut sim, &script(60, &[]));

        assert_eq!(ticks_where(&ticks, player_died), [18]);
        let body = sim.player_body();
        assert!(body.is_dead());
        assert_eq!(body.status(BodyPart::Head), Some(0));
        assert_eq!(body.health(), 50);
        assert_eq!(count(&ticks, player_hit), 5);
        assert_eq!(count(&ticks, enemy_fired), 5);
    }

    #[test]
    fn enemy_shots_to_the_torso_kill_when_health_is_gone() {
        let mut sim = SearchlightSim::start(duel(&[]), config());

        let ticks = run(&mut sim, &script(80, &[]));

        assert_eq!(ticks_where(&ticks, player_died), [38]);
        let body = sim.player_body();
        assert!(body.is_dead());
        assert_eq!(body.health(), 0);
        assert_eq!(body.status(BodyPart::Head), Some(50));
        assert_eq!(count(&ticks, player_hit), 10);
        assert_eq!(count(&ticks, enemy_fired), 10);
    }

    #[test]
    fn spread_is_deterministic_for_a_seed() {
        let hit_pattern = |seed: u64| {
            let mut config = sturdy(config());
            config.enemy.aim_error = 0.05;
            config.enemy.damage = 1;
            config.enemy.seed = seed;
            let mut sim = SearchlightSim::start(duel(&[]), config);
            let ticks = run(&mut sim, &script(300, &[]));
            (
                ticks_where(&ticks, enemy_fired),
                ticks_where(&ticks, player_hit),
            )
        };

        let first = hit_pattern(1);
        let again = hit_pattern(1);
        let other = hit_pattern(2);

        assert_eq!(first, again);
        assert_ne!(first.1, other.1);
        assert!(first.1.len() < first.0.len(), "no shot was off target");
        assert!(!first.1.is_empty(), "no shot was on target");
    }

    #[test]
    fn a_shot_that_clips_another_enemy_is_absorbed() {
        let shooter = Vec3::new(0.0, 0.0, 12.0);
        // Beside the line from the shooter to the player, close enough that a wide spread
        // sometimes strikes it, and turned away so it never shoots.
        let bystander = Vec3::new(0.6, 0.0, 6.0);
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[shooter, bystander],
            &[Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.6, 0.0, 40.0)],
        );
        let mut config = sturdy(config());
        config.enemy.aim_error = 0.2;
        config.enemy.patrol_speed = 0.0;
        let untouched = Body::new(config.body);
        let mut probe = SearchlightSim::start(arena.clone(), config.clone());
        let mut sim = SearchlightSim::start(arena, config);

        let ticks = run(&mut sim, &script(600, &[]));

        // Replay the shooter's spread on a twin sim: the same seed gives the same shots.
        let shooter = probe.targets[0].handle.expect("the shooter spawned");
        let eye = probe
            .world
            .character(shooter)
            .expect("alive")
            .eye_position();
        let aim = probe.player_aim_point();
        let clipped = (0..count(&ticks, enemy_fired))
            .filter(|_| {
                let direction = probe.with_spread(aim - eye, probe.enemy.aim_error);
                matches!(
                    resolve_shot(
                        &probe.world,
                        ShotRay {
                            origin: eye,
                            direction,
                            range: probe.enemy.sight_range,
                            ignore: Some(shooter),
                        },
                    ),
                    Some(Strike {
                        tag: SurfaceTag::Part { target: 1, .. },
                        ..
                    })
                )
            })
            .count();
        assert!(clipped > 0, "no shot struck the bystander");

        assert!(
            count(&ticks, enemy_fired) > 100,
            "{} shots",
            count(&ticks, enemy_fired)
        );
        assert_eq!(sim.enemy_body(1), Some(&untouched));
    }

    #[test]
    fn a_killed_enemy_stops_moving_and_firing() {
        // Walking away from the player, who shoots it in the back of the head.
        let away = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
        let mut config_a = config();
        set_round_damage(&mut config_a, 30);
        let mut walking = SearchlightSim::start(away, config_a);
        // Facing the player, who answers its first shot with a killing one.
        let mut config_b = config();
        set_round_damage(&mut config_b, PLAYER_ONE_SHOT);
        let mut firing = SearchlightSim::start(duel(&[]), config_b);

        run(&mut walking, &script(5, &[]));
        let before = walking.enemy_state(0).expect("alive unshot").position;
        let walked = run(&mut walking, &script(3, &[0]));
        let killed = run(&mut walking, &script(2, &[0]));
        let after_death = run(&mut walking, &script(60, &[]));
        let shooting = run(&mut firing, &script(90, &[3]));

        assert!(before.z > ENEMY_SPAWN.z + 0.02, "never walked: {before:?}");
        assert!(
            walked
                .iter()
                .flatten()
                .any(|fb| hit_of(fb) == Some((0, BodyPart::Head)))
        );
        assert!(
            killed[1].contains(&Feedback::EnemyDied { target: 0 }),
            "{killed:?}"
        );
        assert!(walking.enemy_state(0).is_none());
        assert!(walking.enemy_body(0).is_some_and(Body::is_dead));
        assert!(after_death.iter().all(Vec::is_empty), "{after_death:?}");
        assert_eq!(ticks_where(&shooting, enemy_fired), [2]);
        assert_eq!(
            ticks_where(&shooting, |fb| *fb == Feedback::EnemyDied { target: 0 }),
            [4]
        );
        assert_eq!(count(&shooting, player_hit), 1);
        assert_eq!(firing.player_body().health(), 90);
        assert!(firing.enemy_state(0).is_none());
    }

    #[test]
    fn shots_pass_through_where_a_dead_enemy_stood() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[ENEMY_SPAWN, Vec3::new(0.0, 0.0, 16.0)],
            &[AWAY_FROM_PLAYER],
        );
        let mut config = config();
        set_round_damage(&mut config, PLAYER_ONE_SHOT);
        let mut sim = SearchlightSim::start(arena, config);

        let ticks = run(&mut sim, &script(8, &[0, 3]));

        assert!(
            ticks[1].contains(&Feedback::EnemyDied { target: 0 }),
            "{ticks:?}"
        );
        let second: Vec<_> = ticks[3..].iter().flatten().filter_map(hit_of).collect();
        assert_eq!(second, [(1, BodyPart::Head)], "{ticks:?}");
    }

    #[test]
    fn an_enemy_killed_this_tick_does_not_fire() {
        let mut config = config();
        set_round_damage(&mut config, PLAYER_ONE_SHOT);
        let mut control = SearchlightSim::start(duel(&[]), config.clone());
        let mut contested = SearchlightSim::start(duel(&[]), config);

        let undisturbed = run(&mut control, &script(60, &[]));
        let shot_down = run(&mut contested, &script(60, &[1]));

        assert_eq!(ticks_where(&undisturbed, enemy_fired)[0], 2);
        assert!(
            shot_down[2].contains(&Feedback::EnemyDied { target: 0 }),
            "{shot_down:?}"
        );
        assert_eq!(count(&shot_down, enemy_fired), 0);
        assert_eq!(count(&shot_down, player_hit), 0);
        assert_eq!(contested.player_body().health(), 100);
    }

    #[test]
    fn an_enemy_does_not_fire_at_a_player_behind_it() {
        let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
        let mut sim = SearchlightSim::start(arena, config());

        let ticks = run(&mut sim, &script(180, &[]));

        assert_eq!(count(&ticks, enemy_fired), 0);
        assert_eq!(count(&ticks, player_hit), 0);
        let at = sim.enemy_state(0).expect("alive").position;
        assert!(at.z > ENEMY_SPAWN.z + 3.0, "stopped patrolling: {at:?}");
    }

    #[test]
    fn an_enemy_stops_firing_when_the_player_ducks_behind_a_wall() {
        let wall = (Vec3::new(1.0, 0.0, 5.0), Vec3::new(9.0, 4.0, 5.5));
        let arena = arena_with(
            &[wall],
            Vec3::ZERO,
            &[ENEMY_SPAWN],
            &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
        );
        let mut sim = SearchlightSim::start(arena, sturdy(config()));
        let turn_and_walk = |first: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        let mut exposed = Vec::new();
        let mut first = true;
        while sim.player().position.x < 4.5 {
            sim.tick(&turn_and_walk(first), DT);
            exposed.push(sim.drain_feedback());
            first = false;
            assert!(exposed.len() < 300, "the player never got behind the wall");
        }
        let enemy_when_hidden = sim.enemy_state(0).expect("alive").position;
        let hidden = run(&mut sim, &script(90, &[]));

        assert!(
            count(&exposed, enemy_fired) > 0,
            "it never fired in the open"
        );
        assert_eq!(count(&hidden, enemy_fired), 0);
        assert_eq!(count(&hidden, player_hit), 0);
        let enemy_now = sim.enemy_state(0).expect("alive").position;
        assert!(
            horizontal(enemy_now, enemy_when_hidden) > 0.5,
            "it did not resume its patrol: {enemy_when_hidden:?} -> {enemy_now:?}"
        );
    }

    #[test]
    fn a_dead_player_freezes_the_arena() {
        // The first enemy kills the player; the second walks away from them unaware.
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[ENEMY_SPAWN, Vec3::new(25.0, 0.0, 5.0)],
            &[TOWARD_PLAYER, Vec3::new(40.0, 0.0, 5.0)],
        );
        let mut config = config();
        config.enemy.damage = 100;
        config.enemy.reaction_ticks = 30;
        let mut sim = SearchlightSim::start(arena, config);
        let walker_start = sim.enemy_state(1).expect("spawned").position;

        let mut ticks: Vec<Vec<Feedback>> = Vec::new();
        while !ticks.iter().flatten().any(player_died) {
            ticks.extend(run(&mut sim, &script(1, &[])));
            assert!(ticks.len() < 300, "the player never died");
        }
        let walker_at_death = sim.enemy_state(1).expect("alive").position;
        let player_at_death = sim.player();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let restless = SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                jump: true,
                ..CharacterCommand::default()
            },
            fire: true,
            reload: true,
            check: true,
            ..SearchlightCommand::default()
        };
        let frozen = run(&mut sim, &[restless; 90]);

        assert!(walker_at_death.x > walker_start.x + 0.5, "it never walked");
        assert!(frozen.iter().all(Vec::is_empty), "{frozen:?}");
        let walker_after = sim.enemy_state(1).expect("alive").position;
        assert!(horizontal(walker_after, walker_at_death) < 1e-4);
        assert!((sim.player().position - player_at_death.position).length() < 1e-4);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
    }

    #[test]
    fn no_enemy_fires_once_the_player_is_dead() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
            &[TOWARD_PLAYER],
        );
        let mut config = config();
        config.enemy.damage = 100;
        let mut sim = SearchlightSim::start(arena, config);

        let ticks = run(&mut sim, &script(120, &[]));

        let death = ticks_where(&ticks, player_died);
        assert_eq!(death.len(), 1, "{ticks:?}");
        let fired_that_tick = ticks[death[0]].iter().filter(|fb| enemy_fired(fb)).count();
        assert_eq!(fired_that_tick, 1, "{:?}", ticks[death[0]]);
        assert_eq!(count(&ticks, enemy_fired), 1);
        assert_eq!(count(&ticks, player_hit), 1);
    }

    /// The player killed by one of two enemies after dropping the other, then restarted.
    fn dead_player_in_a_busy_arena() -> (SearchlightSim, Arc<Arena>, SimConfig) {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[ENEMY_SPAWN, Vec3::new(3.0, 0.0, 10.0)],
            &[TOWARD_PLAYER],
        );
        let mut config = config();
        set_round_damage(&mut config, PLAYER_ONE_SHOT);
        config.enemy.damage = 100;
        config.enemy.aim_error = 0.05;
        let mut sim = SearchlightSim::start(arena.clone(), config.clone());
        let mut dead = false;
        for tick in 0..2000 {
            sim.tick(&if tick == 0 { pull() } else { idle() }, DT);
            dead |= sim.drain_feedback().iter().any(player_died);
            if dead {
                break;
            }
        }
        assert!(dead, "the player never died");
        (sim, arena, config)
    }

    #[test]
    fn a_restart_after_a_reload_restores_the_kit_from_the_config() {
        let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
        let mut config = test_config(rifle_from(mag(30, 10)), vec![mag(30, 30)]);
        crate::test_support::set_eye_above_centre(&mut config, HEAD_HEIGHT);
        config.enemy.damage = 100;
        config.enemy.reaction_ticks = 40;
        let fresh = SearchlightSim::start(arena.clone(), config.clone());
        let mut sim = SearchlightSim::start(arena, config);
        let reload = SearchlightCommand {
            reload: true,
            ..idle()
        };
        let mut dead = false;
        for tick in 0..2000 {
            sim.tick(&if tick == 0 { reload } else { idle() }, DT);
            dead |= sim.drain_feedback().iter().any(player_died);
            if dead {
                break;
            }
        }
        assert!(dead, "the player never died");
        assert_ne!(
            sim.rig(),
            fresh.rig(),
            "the reload should have moved magazines"
        );
        assert_eq!(
            sim.loadout().inventory(),
            [searchlight_rules::Item::Magazine(mag(30, 9))],
            "the reload stowed the ejected magazine in the inventory"
        );

        sim.tick(&restart(), DT);

        assert_eq!(sim.rig(), fresh.rig());
        assert_eq!(sim.rifle(), fresh.rifle());
        assert_eq!(sim.loadout().inventory(), fresh.loadout().inventory());
    }

    #[test]
    fn restart_after_death_matches_a_fresh_start() {
        let (mut restarted, arena, config) = dead_player_in_a_busy_arena();
        let mut fresh = SearchlightSim::start(arena, config);
        assert!(
            restarted.enemy_state(0).is_none(),
            "the setup killed the first enemy"
        );

        restarted.tick(&restart(), DT);

        assert_eq!(restarted.player(), fresh.player());
        assert_eq!(restarted.player_body(), fresh.player_body());
        assert!(!restarted.player_body().is_dead());
        assert_eq!(restarted.rifle(), fresh.rifle());
        assert_eq!(restarted.rig(), fresh.rig());
        assert_eq!(restarted.enemy_count(), fresh.enemy_count());
        for index in 0..fresh.enemy_count() {
            assert_eq!(
                restarted.enemy_state(index),
                fresh.enemy_state(index),
                "{index}"
            );
            assert_eq!(
                restarted.enemy_body(index),
                fresh.enemy_body(index),
                "{index}"
            );
        }
        assert_eq!(restarted.pending_feedback(), fresh.pending_feedback());
        let commands = script(300, &[0]);
        assert_eq!(run(&mut restarted, &commands), run(&mut fresh, &commands));
        assert_eq!(restarted.player(), fresh.player());
    }

    #[test]
    fn restart_replays_the_spread_of_a_fresh_start() {
        let (mut restarted, arena, config) = dead_player_in_a_busy_arena();
        let mut fresh = SearchlightSim::start(arena, config);
        assert_ne!(restarted.rng, fresh.rng, "enemies fired before the restart");

        restarted.tick(&restart(), DT);

        let aim = Vec3::new(0.0, 0.0, 5.0);
        for _ in 0..4 {
            assert_eq!(
                restarted.with_spread(aim, restarted.enemy.aim_error),
                fresh.with_spread(aim, fresh.enemy.aim_error)
            );
        }
    }

    #[test]
    fn a_dead_player_in_an_arena_sim_restarts_to_a_living_one() {
        let mut sim = SearchlightSim::start(arena_with(&[], Vec3::ZERO, &[], &[]), config());
        sim.player_body.hit(BodyPart::Torso, 1_000);
        assert!(sim.player_body().is_dead());

        sim.tick(&restart(), DT);

        assert!(!sim.player_body().is_dead());
    }

    #[test]
    fn a_dead_player_in_a_sim_built_without_an_arena_restarts_to_a_living_one() {
        let mut sim =
            SearchlightSim::new(crate::test_support::flat_floor(), Vec3::ZERO, &[], config());
        sim.player_body.hit(BodyPart::Torso, 1_000);
        assert!(sim.player_body().is_dead());

        sim.tick(&restart(), DT);

        assert!(!sim.player_body().is_dead());
    }

    #[test]
    fn restart_while_alive_does_nothing() {
        let arena = duel(&[]);
        let mut config = config();
        set_round_damage(&mut config, PLAYER_ONE_SHOT);
        let mut pressed = SearchlightSim::start(arena.clone(), config.clone());
        let mut control = SearchlightSim::start(arena, config);
        let walk = SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let lead_in = [walk; 5];
        let with_restart = SearchlightCommand {
            restart: true,
            ..walk
        };
        run(&mut pressed, &lead_in);
        run(&mut control, &lead_in);

        let after_restart = run(&mut pressed, &[with_restart, pull(), idle(), idle()]);
        let after_nothing = run(&mut control, &[walk, pull(), idle(), idle()]);

        assert_eq!(after_restart, after_nothing);
        assert_eq!(pressed.player(), control.player());
        assert_eq!(pressed.player_body(), control.player_body());
        assert_eq!(pressed.rifle(), control.rifle());
        assert_eq!(pressed.enemy_state(0), control.enemy_state(0));
        assert_eq!(pressed.enemy_body(0), control.enemy_body(0));
        assert!(pressed.player().position.z > 0.05, "the walk was undone");
    }

    #[test]
    fn the_players_hit_volumes_are_a_dummys_tagged_as_the_player() {
        let player = player_hit_volumes();
        let dummy = dummy_hit_volumes(0);

        for (own, theirs) in player.iter().zip(&dummy) {
            assert_eq!(own.offset, theirs.offset);
            assert_eq!(own.half_extents, theirs.half_extents);
            let tag = SurfaceTag::try_from(own.tag).expect("a surface tag");
            let expected = SurfaceTag::try_from(theirs.tag).expect("a surface tag");
            let (SurfaceTag::Player(part), SurfaceTag::Part { part: same, .. }) = (tag, expected)
            else {
                panic!("{tag:?} / {expected:?}");
            };
            assert_eq!(part, same);
        }
    }

    /// Low enough that the sight and shot rays at head height pass over it, high enough to
    /// stop a ray to the hide height: behind it, as seen from the player, is cover.
    const LOW_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
    const SHIELDED: Vec3 = Vec3::new(4.0, 0.0, 10.0);
    const DECOY: Vec3 = Vec3::new(-2.0, 0.0, 10.0);
    /// Two shielded points near the enemies spawned at `ENEMY_SPAWN` and `NEIGHBOUR_SPAWN`:
    /// `NEAR_COVER` is the nearer to both.
    const NEAR_COVER: Vec3 = Vec3::new(1.2, 0.0, 10.0);
    const FAR_COVER: Vec3 = Vec3::new(5.5, 0.0, 10.0);
    const NEIGHBOUR_SPAWN: Vec3 = Vec3::new(3.0, 0.0, 10.0);

    fn with_covers(arena: Arc<Arena>, covers: &[Vec3]) -> Arc<Arena> {
        let mut arena = (*arena).clone();
        arena.covers = covers.to_vec();
        Arc::new(arena)
    }

    /// Behind the enemy at `ENEMY_SPAWN`, off its straight walk to `SHIELDED`.
    const BYSTANDER_SPAWN: Vec3 = Vec3::new(-3.0, 0.0, 10.0);

    /// A player sturdy enough to outlive these scenarios however long the enemies fire.
    fn cover_config() -> SimConfig {
        let mut config = config();
        config.enemy.damage = 1;
        config.body.max_health = 1_000_000;
        config
    }

    fn shoot_at(sim: &SearchlightSim, index: usize) -> SearchlightCommand {
        let at = sim
            .enemy_state(index)
            .expect("the enemy to shoot at is alive")
            .position;
        let player = sim.player();
        let bearing = (at.x - player.position.x).atan2(at.z - player.position.z);
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: bearing - player.yaw,
                ..CharacterCommand::default()
            },
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn enemy_at(sim: &SearchlightSim, index: usize) -> Vec3 {
        sim.enemy_state(index).expect("the enemy is alive").position
    }

    fn fired_by(target: u16) -> impl Fn(&Feedback) -> bool {
        move |feedback| matches!(feedback, Feedback::EnemyFired { target: fired, .. } if *fired == target)
    }

    #[test]
    fn an_enemy_hit_by_the_player_runs_to_cover() {
        let arena = with_covers(duel(&[LOW_WALL]), &[DECOY, SHIELDED]);
        let mut sim = SearchlightSim::start(arena, cover_config());

        let ticks = run(&mut sim, &script(300, &[0]));

        let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
        assert_eq!(hits, [(0, BodyPart::Head)], "{:?}", &ticks[..3]);
        let at = enemy_at(&sim, 0);
        assert!(
            horizontal(at, SHIELDED) < 1.0,
            "not at the shielded point: {at:?}"
        );
    }

    /// A low wall between the enemy at `ENEMY_SPAWN` and `COVER_BEHIND_WALL`, wide enough that
    /// a straight run to the cover meets it.
    const COVER_WALL: (Vec3, Vec3) = (Vec3::new(-3.0, 0.0, 13.0), Vec3::new(3.0, 1.2, 13.4));
    const COVER_BEHIND_WALL: Vec3 = Vec3::new(0.0, 0.0, 16.0);

    fn walled_cover_sim() -> SearchlightSim {
        let arena = with_covers(duel(&[COVER_WALL]), &[COVER_BEHIND_WALL]);
        SearchlightSim::start(arena, cover_config())
    }

    /// Horizontal distance from `at` to the wall's footprint.
    fn distance_to_wall(at: Vec3) -> f32 {
        let (min, max) = COVER_WALL;
        let dx = (min.x - at.x).max(at.x - max.x).max(0.0);
        let dz = (min.z - at.z).max(at.z - max.z).max(0.0);
        dx.hypot(dz)
    }

    /// The enemy's position after each of `ticks` ticks, the player firing on the first.
    fn enemy_track(sim: &mut SearchlightSim, ticks: usize) -> Vec<Vec3> {
        script(ticks, &[0])
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                sim.drain_feedback();
                enemy_at(sim, 0)
            })
            .collect()
    }

    #[test]
    fn an_enemy_hit_behind_a_wall_walks_around_it_to_cover() {
        let mut sim = walled_cover_sim();
        let cover_ticks = sim.enemy.cover_ticks as usize;

        let track = enemy_track(&mut sim, cover_ticks);

        let last = *track.last().expect("the track has a tick");
        assert!(
            horizontal(last, COVER_BEHIND_WALL) < 1.0,
            "not at the cover point: {last:?}"
        );
        let pressed = track
            .iter()
            .map(|&at| distance_to_wall(at) <= CAPSULE_RADIUS + 0.02)
            .fold((0_u32, 0_u32), |(run, longest), pressed| {
                let run = if pressed { run + 1 } else { 0 };
                (run, longest.max(run))
            })
            .1;
        assert!(
            pressed <= 1,
            "the enemy stood against the wall for {pressed} ticks"
        );
    }

    #[test]
    fn cover_inside_a_closed_box_is_never_offered() {
        let pen_point = Vec3::new(8.0, 0.0, 14.0);
        let pen = [
            (Vec3::new(6.0, 0.0, 12.0), Vec3::new(10.0, 1.2, 12.4)),
            (Vec3::new(6.0, 0.0, 15.6), Vec3::new(10.0, 1.2, 16.0)),
            (Vec3::new(6.0, 0.0, 12.0), Vec3::new(6.4, 1.2, 16.0)),
            (Vec3::new(9.6, 0.0, 12.0), Vec3::new(10.0, 1.2, 16.0)),
        ];
        let arena = with_covers(duel(&pen), &[pen_point]);
        let mut sim = SearchlightSim::start(arena, cover_config());

        let track = enemy_track(&mut sim, 300);

        let last = *track.last().expect("the track has a tick");
        assert!(
            horizontal(last, ENEMY_SPAWN) < 1.0,
            "the enemy left its spot for the sealed pen: {last:?}"
        );
    }

    #[test]
    fn an_enemy_skips_a_nearer_sealed_pen_for_a_reachable_cover_point() {
        let pen_point = Vec3::new(8.0, 0.0, 14.0);
        let open_point = Vec3::new(-12.0, 0.0, 14.0);
        let boxes = [
            (Vec3::new(6.0, 0.0, 12.0), Vec3::new(10.0, 1.2, 12.4)),
            (Vec3::new(6.0, 0.0, 15.6), Vec3::new(10.0, 1.2, 16.0)),
            (Vec3::new(6.0, 0.0, 12.0), Vec3::new(6.4, 1.2, 16.0)),
            (Vec3::new(9.6, 0.0, 12.0), Vec3::new(10.0, 1.2, 16.0)),
            (Vec3::new(-15.0, 0.0, 12.6), Vec3::new(-9.0, 1.2, 13.0)),
        ];
        let arena = with_covers(duel(&boxes), &[pen_point, open_point]);
        let mut sim = SearchlightSim::start(arena, cover_config());
        let cover_ticks = sim.enemy.cover_ticks as usize;
        let arrive = sim.enemy.arrive_radius;

        let track = enemy_track(&mut sim, cover_ticks);

        let last = *track.last().expect("the track has a tick");
        assert!(
            horizontal(last, open_point) <= arrive,
            "not at the reachable point: {last:?}"
        );
    }

    #[test]
    fn two_runs_send_the_enemy_the_same_way_to_the_same_cover() {
        let mut first = walled_cover_sim();
        let mut second = walled_cover_sim();
        let cover_ticks = first.enemy.cover_ticks as usize;

        let one = enemy_track(&mut first, cover_ticks);
        let other = enemy_track(&mut second, cover_ticks);

        assert_eq!(one, other);
        let last = *one.last().expect("the track has a tick");
        assert!(
            horizontal(last, COVER_BEHIND_WALL) < 1.0,
            "not at the cover point: {last:?}"
        );
    }

    #[test]
    fn an_enemy_in_the_shipped_arena_takes_cover_when_shot() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
        let (level, markers) = arena::load(&path).expect("the shipped arena loads");
        let mut arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");
        arena.enemy_spawns.retain(|spawn| spawn.x.abs() < 0.1);
        assert_eq!(
            arena.enemy_spawns.len(),
            1,
            "the test needs the enemy on x = 0"
        );
        arena.player_spawn = Vec3::new(0.0, 0.0, -5.0);
        let spawn = arena.enemy_spawns[0];
        let nearest = arena
            .covers
            .iter()
            .copied()
            .min_by(|a, b| horizontal(*a, spawn).total_cmp(&horizontal(*b, spawn)))
            .expect("the shipped arena has cover points");
        assert!(
            horizontal(nearest, spawn) < 15.0,
            "no cover point within range of the enemy"
        );
        let first_enemy =
            u16::try_from(arena.dummy_spawns.len()).expect("a few dummies fit a target number");
        let mut sim = SearchlightSim::start(Arc::new(arena), cover_config());

        let ticks = run(&mut sim, &script(400, &[0]));

        let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
        assert_eq!(hits, [(first_enemy, BodyPart::Head)], "{:?}", &ticks[..3]);
        let at = enemy_at(&sim, 0);
        assert!(
            horizontal(at, nearest) < 1.0,
            "not at the cover point {nearest:?}: {at:?}"
        );
    }

    #[test]
    fn a_hit_that_kills_sends_nobody_to_cover() {
        let arena = with_covers(
            arena_with(
                &[LOW_WALL],
                Vec3::ZERO,
                &[ENEMY_SPAWN, BYSTANDER_SPAWN],
                &[TOWARD_PLAYER],
            ),
            &[SHIELDED],
        );
        let mut lethal = cover_config();
        set_round_damage(&mut lethal, PLAYER_ONE_SHOT);
        let mut wounding = cover_config();
        set_round_damage(&mut wounding, 30);
        let mut killer = SearchlightSim::start(arena.clone(), lethal);
        let mut control = SearchlightSim::start(arena, wounding);

        let killed = run(&mut killer, &script(300, &[0]));
        run(&mut control, &script(300, &[0]));

        assert_eq!(
            count(&killed, |fb| *fb == Feedback::EnemyDied { target: 0 }),
            1,
            "{:?}",
            killed[0]
        );
        assert!(killer.enemy_state(0).is_none());
        assert!(
            horizontal(enemy_at(&control, 0), SHIELDED) < 1.0,
            "the control enemy did not take cover: {:?}",
            enemy_at(&control, 0)
        );
        assert!(
            horizontal(enemy_at(&killer, 1), BYSTANDER_SPAWN) < 1.0,
            "the bystander ran for cover: {:?}",
            enemy_at(&killer, 1)
        );
    }

    fn two_enemies_and_two_shielded_points() -> Arc<Arena> {
        with_covers(
            arena_with(
                &[LOW_WALL],
                Vec3::ZERO,
                &[ENEMY_SPAWN, NEIGHBOUR_SPAWN],
                &[TOWARD_PLAYER],
            ),
            &[NEAR_COVER, FAR_COVER],
        )
    }

    #[test]
    fn two_enemies_hit_together_take_different_cover_points() {
        let mut config = cover_config();
        config.cooldown_ticks = 0;
        let mut sim = SearchlightSim::start(two_enemies_and_two_shielded_points(), config);

        let first = shoot_at(&sim, 0);
        sim.tick(&first, DT);
        let second = shoot_at(&sim, 1);
        sim.tick(&second, DT);
        let mut ticks = vec![sim.drain_feedback()];
        ticks.extend(run(&mut sim, &script(300, &[])));

        let mut struck: Vec<u16> = ticks
            .iter()
            .flatten()
            .filter_map(hit_of)
            .map(|(target, _)| target)
            .collect();
        struck.sort_unstable();
        assert_eq!(struck, [0, 1], "both enemies must be hit");
        assert!(
            horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
            "the first enemy is at {:?}",
            enemy_at(&sim, 0)
        );
        assert!(
            horizontal(enemy_at(&sim, 1), FAR_COVER) < 1.0,
            "the second enemy is at {:?}",
            enemy_at(&sim, 1)
        );
    }

    #[test]
    fn a_dead_enemys_cover_point_is_free_again() {
        let mut config = cover_config();
        config.cooldown_ticks = 0;
        let mut sim = SearchlightSim::start(two_enemies_and_two_shielded_points(), config);
        let first = shoot_at(&sim, 0);
        sim.tick(&first, DT);
        run(&mut sim, &script(120, &[]));
        assert!(
            horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
            "the first enemy never reached the near point: {:?}",
            enemy_at(&sim, 0)
        );

        let finisher = shoot_at(&sim, 0);
        let killed = run_until_settled(&mut sim, &finisher);
        let second = shoot_at(&sim, 1);
        sim.tick(&second, DT);
        run(&mut sim, &script(300, &[]));

        assert!(
            killed.contains(&Feedback::EnemyDied { target: 0 }),
            "{killed:?}"
        );
        assert!(
            horizontal(enemy_at(&sim, 1), NEAR_COVER) < 1.0,
            "the second enemy is at {:?}, not at the freed point",
            enemy_at(&sim, 1)
        );
    }

    #[test]
    fn an_enemy_at_cover_fires_at_the_player() {
        let arena = with_covers(duel(&[LOW_WALL]), &[SHIELDED]);
        let mut sim = SearchlightSim::start(arena, cover_config());
        sim.tick(&pull(), DT);
        sim.drain_feedback();
        let mut waited = 0;
        while horizontal(enemy_at(&sim, 0), SHIELDED) > 0.6 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
            waited += 1;
            assert!(waited < 300, "never reached cover: {:?}", enemy_at(&sim, 0));
        }

        let ticks = run(&mut sim, &script(120, &[]));

        assert!(
            count(&ticks, enemy_fired) >= 5,
            "{} shots",
            count(&ticks, enemy_fired)
        );
        assert!(
            count(&ticks, player_hit) >= 5,
            "{} hits",
            count(&ticks, player_hit)
        );
        assert!(horizontal(enemy_at(&sim, 0), SHIELDED) < 1.0);
    }

    /// A wall near the player: walking east past it, the player leaves the sight of an enemy
    /// ten metres ahead at x = 1.1 or so, with the wall far from the enemy's way there.
    const SIDE_WALL: (Vec3, Vec3) = (Vec3::new(1.0, 0.0, 0.8), Vec3::new(9.0, 4.0, 1.0));
    const LAST_SEEN: Vec3 = Vec3::new(1.1, 0.0, 0.0);

    /// The enemy ten metres ahead of the player, a waypoint beside it and a far one behind,
    /// and the player walking east behind `SIDE_WALL`.
    fn player_ducks_behind_the_side_wall() -> SearchlightSim {
        let arena = arena_with(
            &[SIDE_WALL],
            Vec3::ZERO,
            &[ENEMY_SPAWN],
            &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
        );
        let mut config = cover_config();
        config.enemy.arrive_radius = 2.5;
        config.enemy.patrol_speed = 1.0;
        config.enemy.chase_ticks = 600;
        let mut sim = SearchlightSim::start(arena, config);
        let turn_and_walk = |first: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut first = true;
        let mut walked = 0;
        while sim.player().position.x < 4.0 {
            sim.tick(&turn_and_walk(first), DT);
            sim.drain_feedback();
            first = false;
            walked += 1;
            assert!(walked < 300, "the player never got behind the wall");
        }
        sim
    }

    #[test]
    fn an_enemy_chases_a_player_who_ducks_behind_a_wall() {
        let mut sim = player_ducks_behind_the_side_wall();

        let mut closest = f32::MAX;
        for _ in 0..500 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
            closest = closest.min(horizontal(enemy_at(&sim, 0), LAST_SEEN));
        }

        assert!(
            closest < 3.0,
            "the enemy never came within 3 m of the last seen position, closest {closest} m"
        );
    }

    #[test]
    fn a_chasing_enemy_that_finds_nothing_patrols_again() {
        let mut sim = player_ducks_behind_the_side_wall();

        let mut arrived = false;
        let mut patrolling_again = false;
        for _ in 0..1500 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
            let at = enemy_at(&sim, 0);
            arrived |= horizontal(at, LAST_SEEN) < 3.0;
            patrolling_again |= arrived && at.z > 12.0;
        }

        assert!(arrived, "the enemy never went to the last seen position");
        assert!(
            patrolling_again,
            "the enemy never walked its route again: {:?}",
            enemy_at(&sim, 0)
        );
    }

    /// Waist high: sight and shot rays pass over it, a walking enemy cannot. Across the straight
    /// line between the enemy and the player, and ending well short of both sides' spawns.
    const LOW_BARRIER: (Vec3, Vec3) = (Vec3::new(-3.0, 0.0, 4.9), Vec3::new(3.0, 1.0, 5.1));

    /// How far the position the enemy remembers may sit from the player's centre where it lost
    /// sight: the aim offset to the torso, plus a tick of the player's running.
    const LAST_SEEN_SLACK: f32 = 0.5;

    #[test]
    fn a_chasing_enemy_walks_around_a_wall_to_the_last_seen_position() {
        let mut config = cover_config();
        // The player is lost by running out of range, not by a wall in the way.
        config.enemy.sight_range = 13.0;
        let mut sim = SearchlightSim::start(duel(&[LOW_BARRIER]), config);
        let flee = |first: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                yaw_delta: if first { std::f32::consts::PI } else { 0.0 },
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let first_shot = shoot_at(&sim, 0);
        sim.tick(&first_shot, DT);
        sim.drain_feedback();

        let mut closest_z = f32::MAX;
        let mut lost_at = None;
        let mut closest_to_lost = f32::MAX;
        for tick in 0..500 {
            sim.tick(&flee(tick == 0), DT);
            sim.drain_feedback();
            let enemy = enemy_at(&sim, 0);
            closest_z = closest_z.min(enemy.z);
            if lost_at.is_none()
                && matches!(
                    sim.targets[0].enemy.map(|enemy| enemy.brain),
                    Some(Brain::Chase { .. })
                )
            {
                lost_at = Some(sim.player().position);
            }
            if let Some(lost) = lost_at {
                closest_to_lost = closest_to_lost.min(horizontal(enemy, lost));
            }
        }

        assert!(lost_at.is_some(), "the enemy never lost the player");
        assert!(
            sim.player().position.z < -10.0,
            "the player never ran out of the enemy's range: {:?}",
            sim.player().position
        );
        assert!(
            closest_z < 0.0,
            "the enemy never got past the barrier at z = 5, closest z {closest_z}"
        );
        let reach = sim.enemy.arrive_radius + LAST_SEEN_SLACK;
        assert!(
            closest_to_lost <= reach,
            "the enemy never reached the place it lost the player {lost_at:?}, closest {closest_to_lost} m"
        );
    }

    #[test]
    fn an_enemy_that_loses_a_player_at_a_jump_apex_keeps_chasing_toward_them() {
        let mut sim = SearchlightSim::start(duel(&[]), cover_config());
        run(&mut sim, &script(10, &[]));
        let standing = sim.player().position.y;
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&jump, DT);
        sim.drain_feedback();
        let mut apex = sim.player().position;
        for _ in 0..120 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
            if sim.player().position.y < apex.y {
                break;
            }
            apex = sim.player().position;
        }
        assert!(
            apex.y - standing > 0.9,
            "the jump never rose well off the floor: {apex:?}, standing at {standing}"
        );
        // Nothing can be seen beyond a metre from now on; the player is still airborne.
        sim.enemy.sight_range = 1.0;
        let before = enemy_at(&sim, 0);
        let airborne = sim.player().position;

        sim.tick(&idle(), DT);
        sim.drain_feedback();
        let after_losing_sight = sim.targets[0].enemy.map(|enemy| enemy.brain);
        for _ in 0..5 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
        }

        assert!(
            airborne.y - standing > 0.9,
            "the player landed before sight was lost: {airborne:?}"
        );
        assert!(
            matches!(after_losing_sight, Some(Brain::Chase { .. })),
            "the enemy should keep chasing: {after_losing_sight:?}"
        );
        assert!(
            horizontal(enemy_at(&sim, 0), airborne) < horizontal(before, airborne) - 0.05,
            "the enemy did not walk toward the player: {before:?} -> {:?}",
            enemy_at(&sim, 0)
        );
    }

    /// Full height: neither sight nor a walking enemy passes it. It runs east from just beside
    /// the straight line between the enemy and the player to the edge of the floor, so the only
    /// way past is the west end.
    const FULL_WALL: (Vec3, Vec3) = (Vec3::new(-0.2, 0.0, 4.0), Vec3::new(30.0, 4.0, 4.4));

    #[test]
    fn a_chasing_enemy_rounds_a_full_height_wall_to_where_it_lost_the_player() {
        let mut config = cover_config();
        config.enemy.arrive_radius = 1.0;
        config.enemy.chase_ticks = 900;
        // The player is lost to the wall, and runs on out of range of the wall's west end.
        config.enemy.sight_range = 11.0;
        let arena = arena_with(
            &[FULL_WALL],
            Vec3::new(-3.0, 0.0, 0.0),
            &[ENEMY_SPAWN],
            &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
        );
        let mut sim = SearchlightSim::start(arena, config);
        let step_east = |first: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut lost_at = None;
        let mut closest_to_lost = f32::MAX;

        for tick in 0..900 {
            let command = if tick < 240 {
                step_east(tick == 0)
            } else {
                idle()
            };
            sim.tick(&command, DT);
            sim.drain_feedback();
            if lost_at.is_none()
                && matches!(
                    sim.targets[0].enemy.map(|enemy| enemy.brain),
                    Some(Brain::Chase { .. })
                )
            {
                lost_at = Some(sim.player().position);
            }
            if let Some(lost) = lost_at {
                closest_to_lost = closest_to_lost.min(horizontal(enemy_at(&sim, 0), lost));
            }
        }

        let lost = lost_at.expect("the enemy never lost the player");
        let reach = sim.enemy.arrive_radius + LAST_SEEN_SLACK;
        assert!(
            closest_to_lost <= reach,
            "the enemy never reached {lost:?}, closest {closest_to_lost} m"
        );
    }

    /// A box the player can stand on but no enemy can climb: taller than the 0.5 m autostep.
    const PLATEAU: (Vec3, Vec3) = (Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 1.5, 2.0));

    #[test]
    fn an_enemy_that_loses_a_player_it_cannot_reach_resumes_its_patrol() {
        let top = Vec3::new(0.0, PLATEAU.1.y, 0.0);
        let arena = arena_with(&[PLATEAU], top, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
        let mut sim = SearchlightSim::start(arena, cover_config());
        run(&mut sim, &script(10, &[]));
        let engaged = matches!(
            sim.targets[0].enemy.map(|enemy| enemy.brain),
            Some(Brain::Engage { .. })
        );
        // Nothing can be seen beyond a metre from now on.
        sim.enemy.sight_range = 1.0;

        sim.tick(&idle(), DT);
        sim.drain_feedback();
        let after_losing_sight = sim.targets[0].enemy.map(|enemy| enemy.brain);
        let mut closest_z = f32::MAX;
        for _ in 0..600 {
            sim.tick(&idle(), DT);
            sim.drain_feedback();
            closest_z = closest_z.min(enemy_at(&sim, 0).z);
        }

        assert!(
            sim.player().position.y > 1.0,
            "the player is not on the box"
        );
        assert!(engaged, "the enemy never engaged the player on the box");
        assert!(
            matches!(after_losing_sight, Some(Brain::Patrol { .. })),
            "the enemy should give up at once: {after_losing_sight:?}"
        );
        assert!(
            closest_z > TOWARD_PLAYER.z - 1.0,
            "the enemy walked toward the box, closest z {closest_z}"
        );
        assert!(
            horizontal(enemy_at(&sim, 0), TOWARD_PLAYER) < 1.0,
            "the enemy is not at its waypoint: {:?}",
            enemy_at(&sim, 0)
        );
    }

    #[test]
    fn a_hurt_enemy_with_no_free_cover_keeps_firing() {
        let arena = with_covers(
            arena_with(
                &[LOW_WALL],
                Vec3::ZERO,
                &[ENEMY_SPAWN, NEIGHBOUR_SPAWN],
                &[TOWARD_PLAYER],
            ),
            &[NEAR_COVER],
        );
        let mut config = cover_config();
        config.cooldown_ticks = 0;
        let mut sim = SearchlightSim::start(arena, config);
        let first = shoot_at(&sim, 0);
        sim.tick(&first, DT);
        run(&mut sim, &script(120, &[]));
        assert!(
            horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
            "the first enemy never took the only cover point: {:?}",
            enemy_at(&sim, 0)
        );

        let second = shoot_at(&sim, 1);
        let hit = run_until_hit(&mut sim, &second);
        let ticks = run(&mut sim, &script(400, &[]));

        assert!(hit.iter().filter_map(hit_of).any(|h| h.0 == 1), "{hit:?}");
        assert!(
            count(&ticks, fired_by(1)) >= 30,
            "the second enemy fired {} times",
            count(&ticks, fired_by(1))
        );
        assert!(
            horizontal(enemy_at(&sim, 1), NEIGHBOUR_SPAWN) < 1.0,
            "the second enemy left its place: {:?}",
            enemy_at(&sim, 1)
        );
    }

    #[test]
    fn an_enemy_shot_from_behind_with_no_cover_turns_and_fires_without_walking() {
        let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
        let mut sim = SearchlightSim::start(arena, cover_config());
        let mut farthest: f32 = 0.0;

        let mut ticks = Vec::new();
        for command in script(180, &[0]) {
            ticks.extend(run(&mut sim, &[command]));
            farthest = farthest.max(horizontal(enemy_at(&sim, 0), ENEMY_SPAWN));
        }

        let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
        assert_eq!(hits.len(), 1, "{:?}", &ticks[..3]);
        assert!(
            count(&ticks, enemy_fired) >= 5,
            "{} shots",
            count(&ticks, enemy_fired)
        );
        assert!(
            farthest < 0.3,
            "the enemy walked {farthest} m instead of standing to fight"
        );
    }

    #[test]
    fn a_hurt_enemy_in_an_arena_without_cover_points_keeps_firing() {
        let mut sim = SearchlightSim::start(duel(&[LOW_WALL]), cover_config());

        let ticks = run(&mut sim, &script(400, &[0]));

        assert!(
            count(&ticks[1..], enemy_fired) >= 30,
            "{} shots",
            count(&ticks[1..], enemy_fired)
        );
        assert!(horizontal(enemy_at(&sim, 0), ENEMY_SPAWN) < 1.0);
    }

    /// A wall halfway between the player and `SHIELDED`'s row of points, `top` metres high.
    /// The line from the player's eye (about 1.635 m up) to the hide height behind it
    /// crosses the wall at about 1.27 m; level enemy shots at the player's head pass over it.
    fn midfield_wall(top: f32) -> (Vec3, Vec3) {
        (Vec3::new(-10.0, 0.0, 5.0), Vec3::new(10.0, top, 5.1))
    }

    fn head_aiming_cover_config() -> SimConfig {
        let mut config = cover_config();
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.enemy_aim_at = BodyPart::Head;
        config
    }

    #[test]
    fn a_wall_above_the_line_from_the_players_eye_hides_a_cover_point() {
        let arena = with_covers(duel(&[midfield_wall(1.55)]), &[SHIELDED]);
        let mut sim = SearchlightSim::start(arena, head_aiming_cover_config());

        run(&mut sim, &script(300, &[0]));

        let at = enemy_at(&sim, 0);
        assert!(
            horizontal(at, SHIELDED) < 1.0,
            "the enemy did not take the hidden point: {at:?}"
        );
    }

    #[test]
    fn a_wall_below_the_line_from_the_players_eye_leaves_a_cover_point_in_view() {
        let arena = with_covers(duel(&[midfield_wall(1.2)]), &[SHIELDED]);
        let mut sim = SearchlightSim::start(arena, head_aiming_cover_config());

        let ticks = run(&mut sim, &script(300, &[0]));

        let at = enemy_at(&sim, 0);
        assert!(
            horizontal(at, ENEMY_SPAWN) < 1.0,
            "the enemy ran to a point the player can see: {at:?}"
        );
        assert!(count(&ticks[1..], enemy_fired) >= 30);
    }
}

#[cfg(test)]
mod pinned_behaviour_tests {
    use super::*;
    use crate::test_support::{DT, arena_with, flat_floor, mag, rifle_from, test_config};

    fn assert_close(actual: f32, expected: f32) {
        assert!(
            (actual - expected).abs() < 1e-5,
            "expected {expected}, got {actual}"
        );
    }

    fn draws(seed: u64) -> [u32; 4] {
        let mut rng = SimRng::new(seed, SPREAD_STREAM);
        std::array::from_fn(|_| (next_signed(&mut rng) * 2f32.powi(23) + 2f32.powi(23)) as u32)
    }

    #[test]
    fn spread_signed_draws_for_seed_7_are_pinned() {
        // Top 24 bits of the first four draws are 11041070, 1582717, 8475421, 1962916,
        // mapped to [-1, 1) as k / 2^24 * 2 - 1 (re-derived outside Rust).
        assert_eq!(draws(7), [11_041_070, 1_582_717, 8_475_421, 1_962_916]);
        let mut rng = SimRng::new(7, SPREAD_STREAM);
        assert_close(next_signed(&mut rng), 0.316_198);
        assert_close(next_signed(&mut rng), -0.811_325);
        assert_close(next_signed(&mut rng), 0.010_348);
        assert_close(next_signed(&mut rng), -0.766_002);
    }

    #[test]
    fn different_seeds_draw_different_spread() {
        assert_eq!(draws(0), [7_626_714, 13_892_238, 15_447_443, 11_324_399]);
        assert_ne!(draws(7), draws(0));
    }

    #[test]
    fn the_default_enemy_seed_is_zero() {
        assert_eq!(EnemyTuning::default().seed, 0);
    }

    #[test]
    fn a_zero_aim_error_never_moves_the_aim() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.aim_error = 0.0;
        config.enemy.seed = 7;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let before = sim.rng.clone();

        let aimed = sim.with_spread(Vec3::new(0.0, 0.0, 5.0), sim.enemy.aim_error);

        assert!(aimed.abs_diff_eq(Vec3::Z, 1e-6), "{aimed:?}");
        assert_ne!(sim.rng, before, "the draws are still consumed");
    }

    #[test]
    fn nearest_waypoint_picks_the_closest_on_the_ground_and_faces_it() {
        let spawn = Vec3::new(2.0, 0.0, 10.0);
        let route = [Vec3::new(5.0, 7.0, 14.0), Vec3::new(2.0, 0.0, -10.0)];

        let (index, yaw) = nearest_waypoint(spawn, &route);

        assert_eq!(index, 0);
        assert_close(yaw, 3.0_f32.atan2(4.0));
    }

    #[test]
    fn nearest_waypoint_prefers_a_later_waypoint_when_it_is_closer() {
        let spawn = Vec3::new(-4.0, 0.0, -6.0);
        let route = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(-4.0, 0.0, -9.0)];

        let (index, yaw) = nearest_waypoint(spawn, &route);

        assert_eq!(index, 1);
        assert_close(yaw, std::f32::consts::PI);
    }

    #[test]
    fn spread_turns_the_aim_by_the_next_two_draws_across_and_up() {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        config.enemy.aim_error = 0.5;
        config.enemy.seed = 7;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        let aimed = sim.with_spread(Vec3::new(0.0, 0.0, 5.0), sim.enemy.aim_error);

        // Facing +Z the right-hand axis is -X and up is +Y.
        assert!(
            aimed.abs_diff_eq(Vec3::new(-0.158_099, -0.405_663, 1.0), 1e-5),
            "{aimed:?}"
        );
    }

    #[test]
    fn the_sim_reports_the_configured_maximum_health() {
        let config = test_config(rifle_from(mag(30, 30)), vec![]);
        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        assert_eq!(sim.player_max_health(), 100);
    }

    #[test]
    fn enemies_are_counted_and_indexed_after_the_dummies() {
        let mut arena = (*arena_with(
            &[],
            Vec3::new(0.0, 0.0, -10.0),
            &[Vec3::new(5.0, 0.0, 5.0), Vec3::new(8.0, 0.0, 5.0)],
            &[Vec3::new(10.0, 0.0, 10.0)],
        ))
        .clone();
        arena.dummy_spawns = vec![Vec3::new(-10.0, 0.0, -10.0)];
        let config = test_config(rifle_from(mag(30, 30)), vec![]);

        let sim = SearchlightSim::start(Arc::new(arena), config);

        assert_eq!(sim.enemy_count(), 2);
        assert!(sim.dummy_body(0).is_some());
        assert!(sim.enemy_body(0).is_some());
        assert!(sim.enemy_body(1).is_some());
        assert!(sim.enemy_body(2).is_none());
        assert!(sim.enemy_state(1).is_some());
        assert!(sim.enemy_state(2).is_none());
    }

    #[test]
    fn a_sim_without_enemies_has_none() {
        let config = test_config(rifle_from(mag(30, 30)), vec![]);
        let sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[Vec3::new(3.0, 0.0, 3.0), Vec3::new(6.0, 0.0, 3.0)],
            config,
        );

        assert_eq!(sim.enemy_count(), 0);
    }

    #[test]
    fn an_enemy_shoots_from_its_eye_through_a_gap_only_that_height_clears() {
        // A low wall under a lintel leaves a slot from 1.2 m to 1.8 m; the eye ray crosses it
        // at about 1.65 m, while eyes lower or higher than the configured one are blocked.
        let low = (Vec3::new(-8.0, 0.0, 5.0), Vec3::new(8.0, 1.2, 5.5));
        let lintel = (Vec3::new(-8.0, 1.8, 5.0), Vec3::new(8.0, 4.0, 5.5));
        let arena = arena_with(
            &[low, lintel],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        let mut sim = SearchlightSim::start(arena, config);

        let mut feedback = Vec::new();
        for _ in 0..3 {
            sim.tick(&SearchlightCommand::default(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let hits: Vec<Vec3> = feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::PlayerHit { from, .. } => Some(*from),
                _ => None,
            })
            .collect();
        let eye = sim.enemy_state(0).expect("alive").position + Vec3::Y * 0.72;
        assert_eq!(hits.len(), 1, "{feedback:?}");
        assert!(hits[0].abs_diff_eq(eye, 1e-4), "{:?} vs {eye:?}", hits[0]);
    }
}

#[cfg(test)]
mod god_mode_tests {
    use super::*;
    use crate::test_support::{DT, arena_with, mag, rifle_from, test_config};

    fn duel_sim(aim_at: BodyPart) -> SearchlightSim {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy_aim_at = aim_at;
        SearchlightSim::start(arena, config)
    }

    fn command(god_mode: bool) -> SearchlightCommand {
        SearchlightCommand {
            god_mode,
            ..SearchlightCommand::default()
        }
    }

    /// Ticks `count` times under `god_mode`, returning all the feedback produced.
    fn run(sim: &mut SearchlightSim, count: usize, god_mode: bool) -> Vec<Feedback> {
        let mut feedback = Vec::new();
        for _ in 0..count {
            sim.tick(&command(god_mode), DT);
            feedback.extend(sim.drain_feedback());
        }
        feedback
    }

    fn hits_taken(feedback: &[Feedback]) -> usize {
        feedback
            .iter()
            .filter(|fb| matches!(fb, Feedback::PlayerHit { .. }))
            .count()
    }

    #[test]
    fn god_mode_enemy_hits_take_no_health() {
        let mut sim = duel_sim(BodyPart::Torso);

        let feedback = run(&mut sim, 60, true);

        assert!(hits_taken(&feedback) >= 5, "{feedback:?}");
        assert_eq!(sim.player_body().health(), 100);
        assert!(!sim.player_body().is_dead());
        assert!(!feedback.contains(&Feedback::PlayerDied));
    }

    #[test]
    fn god_mode_head_hits_never_kill() {
        let mut sim = duel_sim(BodyPart::Head);

        let feedback = run(&mut sim, 120, true);

        assert!(hits_taken(&feedback) >= 10, "{feedback:?}");
        assert!(!sim.player_body().is_dead());
        assert_eq!(sim.player_body().status(BodyPart::Head), Some(50));
        assert_eq!(sim.player_body().health(), 100);
        assert!(!feedback.contains(&Feedback::PlayerDied));
    }

    #[test]
    fn god_mode_limb_hits_never_disable_the_limb() {
        let mut sim = duel_sim(BodyPart::LeftLeg);

        let feedback = run(&mut sim, 120, true);

        assert!(hits_taken(&feedback) >= 10, "{feedback:?}");
        assert!(!sim.player_body().is_disabled(BodyPart::LeftLeg));
        assert_eq!(sim.player_body().status(BodyPart::LeftLeg), Some(60));
    }

    #[test]
    fn god_mode_hits_report_the_same_feedback_as_without_it() {
        let mut mortal = duel_sim(BodyPart::Torso);
        let mut immortal = duel_sim(BodyPart::Torso);

        let without = run(&mut mortal, 12, false);
        let with = run(&mut immortal, 12, true);

        assert_eq!(hits_taken(&without), 3);
        assert_eq!(with, without);
        assert_eq!(mortal.player_body().health(), 70);
        assert_eq!(immortal.player_body().health(), 100);
    }

    #[test]
    fn turning_god_mode_off_keeps_current_health() {
        let mut sim = duel_sim(BodyPart::Torso);

        run(&mut sim, 4, false);
        let before = sim.player_body().health();
        run(&mut sim, 8, true);
        let during = sim.player_body().health();
        run(&mut sim, 4, false);
        let after = sim.player_body().health();

        assert_eq!((before, during, after), (90, 90, 80));
    }

    #[test]
    fn god_mode_does_not_revive_a_dead_player() {
        let mut sim = duel_sim(BodyPart::Torso);
        sim.kill_player();

        run(&mut sim, 10, true);

        assert!(sim.player_body().is_dead());
    }
}

#[cfg(test)]
mod grade_tests {
    use moho_physics::CharacterCommand;

    use super::*;
    use crate::test_support::{DT, arena_with, mag, rifle_from, run_until_settled, test_config};

    const ENEMY_SPAWN: Vec3 = Vec3::new(0.0, 0.0, 10.0);
    const TOWARD_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 6.0);

    /// A 30-tick reaction and 12-tick cooldown, so grades separate.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.reaction_ticks = 30;
        config.enemy.cooldown_ticks = 12;
        config.enemy.aim_error = 0.0;
        config
    }

    /// The player at the origin and one enemy of `grade` ten metres ahead, facing the player.
    fn duel(grade: Grade, config: SimConfig) -> SearchlightSim {
        let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
        let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
        sim.spawn_enemy(0, grade).expect("the marker is free");
        sim
    }

    fn command(god_mode: bool) -> SearchlightCommand {
        SearchlightCommand {
            god_mode,
            ..SearchlightCommand::default()
        }
    }

    fn run(sim: &mut SearchlightSim, ticks: usize, god_mode: bool) -> Vec<Vec<Feedback>> {
        (0..ticks)
            .map(|_| {
                sim.tick(&command(god_mode), DT);
                sim.drain_feedback()
            })
            .collect()
    }

    fn count(ticks: &[Vec<Feedback>], matches: impl Fn(&Feedback) -> bool) -> usize {
        ticks.iter().flatten().filter(|fb| matches(fb)).count()
    }

    fn enemy_fired(feedback: &Feedback) -> bool {
        matches!(feedback, Feedback::EnemyFired { .. })
    }

    fn player_hit(feedback: &Feedback) -> bool {
        matches!(feedback, Feedback::PlayerHit { .. })
    }

    #[test]
    fn two_enemies_firing_in_one_tick_each_report_their_own_eye() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[ENEMY_SPAWN, Vec3::new(4.0, 0.0, 10.0)],
            &[TOWARD_PLAYER],
        );
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Rookie)
            .expect("the marker is free");
        sim.spawn_enemy(1, Grade::Rookie)
            .expect("the marker is free");
        let mut shots = Vec::new();

        for _ in 0..150 {
            sim.tick(&command(true), DT);
            let eyes: Vec<Vec3> = (0..2)
                .map(|index| {
                    sim.enemy_state(index)
                        .expect("the enemy lives")
                        .eye_position()
                })
                .collect();
            let fired: Vec<(u16, Vec3)> = sim
                .drain_feedback()
                .into_iter()
                .filter_map(|fb| match fb {
                    Feedback::EnemyFired { target, from } => Some((target, from)),
                    _ => None,
                })
                .collect();
            if fired.len() == 2 {
                shots = fired
                    .into_iter()
                    .map(|(t, from)| (t, from, eyes.clone()))
                    .collect();
                break;
            }
        }

        assert_eq!(shots.len(), 2, "both enemies fire in the same tick");
        let mut targets: Vec<u16> = shots.iter().map(|(target, ..)| *target).collect();
        targets.sort_unstable();
        assert_eq!(targets, [0, 1]);
        for (target, from, eyes) in &shots {
            let eye = eyes[usize::from(*target)];
            assert!(
                from.distance(eye) < 1e-3,
                "enemy {target}: {from:?} vs {eye:?}"
            );
        }
        assert!(
            shots[0].1.distance(shots[1].1) > 3.0,
            "the two shots began at different points: {shots:?}"
        );
    }

    fn first_shot_tick(grade: Grade) -> Option<usize> {
        let mut sim = duel(grade, config());
        run(&mut sim, 150, true)
            .iter()
            .position(|tick| tick.iter().any(enemy_fired))
    }

    #[test]
    fn a_professional_fires_its_first_shot_before_a_rookie() {
        let rookie = first_shot_tick(Grade::Rookie);
        let experienced = first_shot_tick(Grade::Experienced);
        let professional = first_shot_tick(Grade::Professional);

        let (Some(rookie), Some(experienced), Some(professional)) =
            (rookie, experienced, professional)
        else {
            panic!(
                "all fire within 150 ticks: rookie {rookie:?}, experienced {experienced:?}, \
                 professional {professional:?}"
            );
        };
        assert!(
            professional < rookie,
            "professional {professional}, rookie {rookie}"
        );
        assert_eq!(rookie - experienced, 30, "base reaction 30 doubled to 60");
        assert_eq!(
            experienced - professional,
            15,
            "base reaction 30 halved to 15"
        );
    }

    fn shots_and_hits(grade: Grade) -> (usize, usize) {
        let mut config = config();
        // A rookie's 0.06 rad strays 0.6 m at this range, wider than the player's body.
        config.enemy.aim_error = 0.02;
        config.enemy.seed = 11;
        let mut sim = duel(grade, config);

        let ticks = run(&mut sim, 600, true);

        (count(&ticks, enemy_fired), count(&ticks, player_hit))
    }

    #[test]
    fn hits_on_the_player_never_fall_up_the_ladder() {
        let results: Vec<(Grade, (usize, usize))> = Grade::LADDER
            .into_iter()
            .map(|grade| (grade, shots_and_hits(grade)))
            .collect();

        for pair in results.windows(2) {
            let ((below, (_, below_hits)), (grade, (_, hits))) = (pair[0], pair[1]);
            assert!(
                hits >= below_hits,
                "{grade:?} hit {hits}, {below:?} hit {below_hits}: {results:?}"
            );
        }
        let (rookie_shots, rookie_hits) = results[0].1;
        let (professional_shots, professional_hits) = results[4].1;
        assert!(rookie_hits < rookie_shots, "the rookie never missed");
        assert_eq!(
            professional_hits, professional_shots,
            "the professional missed"
        );
        assert!(professional_hits > rookie_hits, "{results:?}");
    }

    #[test]
    fn a_professional_fires_more_shots_than_a_rookie_in_the_same_time() {
        // The ticks of each shot in the 120 ticks from the enemy's own first shot.
        let shot_ticks = |grade| -> Vec<usize> {
            let mut sim = duel(grade, config());
            let ticks = run(&mut sim, 300, true);
            let first = ticks
                .iter()
                .position(|tick| tick.iter().any(enemy_fired))
                .expect("the enemy fires within 300 ticks");
            ticks
                .iter()
                .enumerate()
                .skip(first)
                .take(120)
                .filter(|(_, tick)| tick.iter().any(enemy_fired))
                .map(|(at, _)| at)
                .collect()
        };
        let gaps = |ticks: &[usize]| -> Vec<usize> {
            ticks.windows(2).map(|pair| pair[1] - pair[0]).collect()
        };

        let rookie = shot_ticks(Grade::Rookie);
        let experienced = shot_ticks(Grade::Experienced);
        let professional = shot_ticks(Grade::Professional);

        assert!(rookie.len() > 1, "the rookie never fired twice");
        assert!(
            professional.len() > rookie.len(),
            "{professional:?} vs {rookie:?}"
        );
        assert!(gaps(&rookie).iter().all(|&gap| gap == 24), "{rookie:?}");
        assert!(
            gaps(&experienced).iter().all(|&gap| gap == 12),
            "{experienced:?}"
        );
        assert!(
            gaps(&professional).iter().all(|&gap| gap == 8),
            "{professional:?}"
        );
        assert!(experienced.len() > 1 && professional.len() > 1);
    }

    /// An enemy of `grade` out of sight of the player, as the only target.
    fn calm_enemy(grade: Grade) -> SearchlightSim {
        let mut config = config();
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        duel(grade, config)
    }

    /// The enemy of `grade`'s body after each hit of a fixed sequence, up to and including the
    /// killing one.
    fn bodies_until_dead(grade: Grade) -> Vec<Body> {
        let mut sim = calm_enemy(grade);
        let mut bodies = Vec::new();
        let sequence = [
            (BodyPart::Torso, 30),
            (BodyPart::LeftArm, 20),
            (BodyPart::Torso, 25),
            (BodyPart::Head, 10),
            (BodyPart::RightLeg, 30),
            (BodyPart::Torso, 30),
            (BodyPart::Torso, 30),
        ];
        let from = sim.player().position;
        for (part, damage) in sequence {
            sim.apply_player_hit(0, part, damage, from, from);
            let body = sim.enemy_body(0).expect("the enemy exists").clone();
            let dead = body.is_dead();
            bodies.push(body);
            if dead {
                return bodies;
            }
        }
        panic!("{grade:?} survived the whole sequence");
    }

    #[test]
    fn every_grade_dies_on_the_same_hit_as_an_experienced_enemy() {
        let experienced = bodies_until_dead(Grade::Experienced);

        assert!(experienced.len() > 1, "the sequence kills in one hit");
        for grade in [
            Grade::Rookie,
            Grade::Novice,
            Grade::Veteran,
            Grade::Professional,
        ] {
            let sim = calm_enemy(grade);
            assert_eq!(sim.enemy_grade(0), Some(grade));
            assert_eq!(bodies_until_dead(grade), experienced, "{grade:?}");
        }
    }

    fn health_after_first_hit(grade: Grade) -> u32 {
        let mut sim = duel(grade, config());
        assert_eq!(sim.enemy_grade(0), Some(grade));
        for _ in 0..150 {
            sim.tick(&command(false), DT);
            if sim.drain_feedback().iter().any(player_hit) {
                return sim.player_body().health();
            }
        }
        panic!("{grade:?} never hit the player");
    }

    #[test]
    fn one_hit_from_any_grade_costs_the_player_the_same_health() {
        let experienced = health_after_first_hit(Grade::Experienced);

        let rookie = health_after_first_hit(Grade::Rookie);
        let professional = health_after_first_hit(Grade::Professional);

        assert_eq!(experienced, 90);
        assert_eq!(rookie, experienced);
        assert_eq!(professional, experienced);
    }

    #[test]
    fn marker_start_and_restarted_enemies_are_experienced() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[ENEMY_SPAWN, Vec3::new(3.0, 0.0, 10.0)],
            &[TOWARD_PLAYER],
        );
        let mut sim = SearchlightSim::start(arena, config());
        let at_start = (sim.enemy_grade(0), sim.enemy_grade(1), sim.enemy_grade(2));
        sim.kill_enemy(0);
        sim.tick(&command(true), DT);
        sim.spawn_enemy(0, Grade::Rookie)
            .expect("the dead enemy left marker 0");
        let spawned = sim.enemy_grade(2);
        sim.kill_player();

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(
            at_start,
            (Some(Grade::Experienced), Some(Grade::Experienced), None)
        );
        assert_eq!(spawned, Some(Grade::Rookie));
        assert_eq!(sim.enemy_count(), 2);
        assert_eq!(sim.enemy_grade(0), Some(Grade::Experienced));
        assert_eq!(sim.enemy_grade(1), Some(Grade::Experienced));
        assert_eq!(sim.enemy_grade(2), None);
    }

    #[test]
    fn a_spawned_enemy_keeps_its_grade_after_it_dies() {
        let mut sim = duel(Grade::Veteran, config());
        assert_eq!(sim.enemy_grade(0), Some(Grade::Veteran));

        sim.kill_enemy(0);
        sim.tick(&command(false), DT);

        assert_eq!(sim.enemies_alive(), 0);
        assert_eq!(sim.enemy_grade(0), Some(Grade::Veteran));
    }

    /// Low enough that a shot at head height passes over it, high enough to hide an enemy
    /// standing behind it from the player.
    const LOW_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
    /// Behind `LOW_WALL` as seen from the player.
    const SHIELDED: Vec3 = Vec3::new(4.0, 0.0, 10.0);
    /// A second point behind `LOW_WALL`, for a second enemy to run to.
    const SECOND_SHIELDED: Vec3 = Vec3::new(6.0, 0.0, 10.0);
    /// Closer to the shot at `ENEMY_SPAWN` than the radius, and clear of its capsule.
    const BESIDE_SPAWN: Vec3 = Vec3::new(-1.0, 0.0, 10.0);
    /// Between the player and the enemy at the full width of the arena.
    const TALL_WALL: (Vec3, Vec3) = (Vec3::new(-6.0, 0.0, 5.0), Vec3::new(6.0, 4.0, 5.2));
    /// Metres off the enemy's centre of a shot that passes close to it.
    const NEAR: f32 = 1.0;
    /// Metres off the enemy's centre of a shot that lands far from it.
    const FAR: f32 = 4.0;
    /// Ticks between pulls, longer than the rifle's cooldown.
    const PULL_GAP: usize = 4;

    /// Shots into the open, a player that outlives the enemies' fire and enemies that stand
    /// where they are until something moves them.
    fn cover_config() -> SimConfig {
        let mut config = config();
        config.enemy.damage = 1;
        config.enemy.patrol_speed = 0.0;
        config.body.max_health = 1_000_000;
        config
    }

    /// The player at the origin and one enemy of `grade` ten metres ahead, with a shielded
    /// cover point in reach and `boxes` in the way.
    fn cover_duel(grade: Grade, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
        cover_duel_with(grade, boxes, cover_config())
    }

    fn cover_duel_with(grade: Grade, boxes: &[(Vec3, Vec3)], config: SimConfig) -> SearchlightSim {
        let mut arena = (*arena_with(boxes, Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])).clone();
        arena.covers = vec![SHIELDED];
        let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::Empty);
        sim.spawn_enemy(0, grade).expect("the marker is free");
        sim
    }

    /// A trigger pull with the player turned to pass `wide` metres to the side of the enemy
    /// at `ENEMY_SPAWN`; the player's rifle has no spread.
    fn fire_wide(sim: &SearchlightSim, wide: f32) -> SearchlightCommand {
        fire_past(sim, ENEMY_SPAWN, wide)
    }

    /// A trigger pull passing `wide` metres to the -x side of the floor point `at`.
    fn fire_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
        let from = sim.player().position;
        let distance = horizontal(at, from);
        let bearing = (at.x - from.x).atan2(at.z - from.z) - (wide / distance).asin();
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: bearing - sim.player().yaw,
                ..CharacterCommand::default()
            },
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn horizontal(a: Vec3, b: Vec3) -> f32 {
        Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
    }

    fn enemy_at(sim: &SearchlightSim, index: usize) -> Vec3 {
        sim.enemy_state(index).expect("the enemy is alive").position
    }

    fn at_shielded_point(sim: &SearchlightSim) -> bool {
        horizontal(enemy_at(sim, 0), SHIELDED) < 1.0
    }

    /// Plays `ticks` ticks with a shot `wide` metres off the enemy on each tick in `pulls`
    /// (counted from now), and returns the first tick the enemy stood at the shielded point.
    fn play(sim: &mut SearchlightSim, ticks: usize, pulls: &[usize], wide: f32) -> Option<usize> {
        play_until(sim, ticks, pulls, wide, at_shielded_point)
    }

    /// As [`play`], returning the first tick `done` holds after.
    fn play_until(
        sim: &mut SearchlightSim,
        ticks: usize,
        pulls: &[usize],
        wide: f32,
        done: impl Fn(&SearchlightSim) -> bool,
    ) -> Option<usize> {
        for tick in 0..ticks {
            let command = if pulls.contains(&tick) {
                fire_wide(sim, wide)
            } else {
                SearchlightCommand::default()
            };
            sim.tick(&command, DT);
            sim.drain_feedback();
            if done(sim) {
                return Some(tick);
            }
        }
        None
    }

    fn tick_with(sim: &mut SearchlightSim, command: &SearchlightCommand) {
        sim.tick(command, DT);
        sim.drain_feedback();
    }

    fn idle_for(sim: &mut SearchlightSim, ticks: usize) {
        for _ in 0..ticks {
            tick_with(sim, &SearchlightCommand::default());
        }
    }

    /// `count` pulls, `PULL_GAP` ticks apart.
    fn pulls(count: usize) -> Vec<usize> {
        (0..count).map(|shot| shot * PULL_GAP).collect()
    }

    fn enemy_target(sim: &SearchlightSim, index: usize) -> &Target {
        &sim.targets[sim.dummy_count + index]
    }

    fn claim_of(sim: &SearchlightSim, index: usize) -> Option<usize> {
        enemy_target(sim, index)
            .enemy
            .expect("the target is an enemy")
            .brain
            .claim()
    }

    #[test]
    fn a_professional_reaches_cover_before_a_rookie_under_the_same_near_misses() {
        // Both enemies take the same near misses, then the same wound on the same tick.
        const WOUND_TICK: usize = 20;
        let arrival = |grade: Grade| {
            let mut sim = cover_duel(grade, &[LOW_WALL]);
            let from = sim.player().position;
            for tick in 0..400 {
                let command = if tick < WOUND_TICK && pulls(3).contains(&tick) {
                    fire_wide(&sim, NEAR)
                } else {
                    SearchlightCommand::default()
                };
                if tick == WOUND_TICK {
                    sim.apply_player_hit(0, BodyPart::Head, 30, from, from);
                }
                tick_with(&mut sim, &command);
                if at_shielded_point(&sim) {
                    return Some(tick);
                }
            }
            None
        };

        let professional = arrival(Grade::Professional);
        let rookie = arrival(Grade::Rookie);

        let (Some(professional), Some(rookie)) = (professional, rookie) else {
            panic!("both reach cover: professional {professional:?}, rookie {rookie:?}");
        };
        assert!(
            professional < rookie,
            "professional at tick {professional}, rookie at tick {rookie}"
        );
    }

    #[test]
    fn one_near_miss_sends_a_professional_to_cover() {
        let mut sim = cover_duel(Grade::Professional, &[LOW_WALL]);

        let reached = play(&mut sim, 300, &[0], NEAR);

        assert!(
            reached.is_some(),
            "the professional stayed at {:?}",
            enemy_at(&sim, 0)
        );
    }

    #[test]
    fn near_misses_alone_leave_a_rookie_where_it_stands() {
        let mut rookie = cover_duel(Grade::Rookie, &[LOW_WALL]);
        let mut professional = cover_duel(Grade::Professional, &[LOW_WALL]);

        let rookie_at = play(&mut rookie, 300, &pulls(6), NEAR);
        let professional_at = play(&mut professional, 300, &pulls(6), NEAR);

        assert!(
            professional_at.is_some(),
            "the same shots did not move a professional, so they were not near misses"
        );
        assert_eq!(rookie_at, None);
        assert!(
            horizontal(enemy_at(&rookie, 0), ENEMY_SPAWN) < 0.5,
            "the rookie moved to {:?}",
            enemy_at(&rookie, 0)
        );
        assert_eq!(
            claim_of(&rookie, 0),
            None,
            "the rookie claimed a cover point"
        );
    }

    #[test]
    fn a_hit_sends_a_rookie_to_cover() {
        let mut sim = cover_duel(Grade::Rookie, &[LOW_WALL]);

        let reached = play(&mut sim, 300, &[0], 0.0);

        assert!(
            reached.is_some(),
            "the rookie stayed at {:?}",
            enemy_at(&sim, 0)
        );
        assert_eq!(sim.enemy_body(0).map(Body::is_dead), Some(false));
    }

    #[test]
    fn a_shot_wide_of_the_radius_leaves_a_professional_in_the_open() {
        let mut near = cover_duel(Grade::Professional, &[LOW_WALL]);
        let mut far = cover_duel(Grade::Professional, &[LOW_WALL]);

        let near_at = play(&mut near, 300, &pulls(3), NEAR);
        let far_at = play(&mut far, 300, &pulls(3), FAR);

        assert!(
            near_at.is_some(),
            "the control shots 1 m wide did not move the professional"
        );
        assert_eq!(
            far_at, None,
            "shots 4 m wide sent the professional to cover"
        );
        assert!(
            horizontal(enemy_at(&far, 0), ENEMY_SPAWN) < 0.5,
            "the professional moved to {:?}",
            enemy_at(&far, 0)
        );
    }

    #[test]
    fn a_novice_runs_for_cover_on_its_third_near_miss() {
        let mut sim = cover_duel(Grade::Novice, &[LOW_WALL]);

        let after_two = play(&mut sim, 60, &pulls(2), NEAR);
        let held = horizontal(enemy_at(&sim, 0), ENEMY_SPAWN);
        let after_three = play(&mut sim, 300, &[0], NEAR);

        assert_eq!(after_two, None, "the novice ran after two near misses");
        assert!(held < 0.5, "the novice moved to {:?}", enemy_at(&sim, 0));
        assert!(
            after_three.is_some(),
            "the novice stayed at {:?} after its third near miss",
            enemy_at(&sim, 0)
        );
    }

    #[test]
    fn a_shot_stopped_short_by_a_wall_is_not_a_near_miss() {
        let mut open = cover_duel(Grade::Professional, &[LOW_WALL]);
        let mut walled = cover_duel(Grade::Professional, &[LOW_WALL, TALL_WALL]);

        let open_at = play(&mut open, 300, &pulls(3), NEAR);
        let walled_at = play(&mut walled, 300, &pulls(3), NEAR);

        assert!(
            open_at.is_some(),
            "the control shots without the wall did not move the professional"
        );
        assert_eq!(
            walled_at, None,
            "a shot the wall stopped scared the professional"
        );
        assert!(
            horizontal(enemy_at(&walled, 0), ENEMY_SPAWN) < 0.5,
            "the professional moved to {:?}",
            enemy_at(&walled, 0)
        );

        let mut open = cover_duel(Grade::Experienced, &[LOW_WALL]);
        let mut walled = cover_duel(Grade::Experienced, &[LOW_WALL, TALL_WALL]);
        play(&mut open, 30, &pulls(1), NEAR);
        play(&mut walled, 30, &pulls(1), NEAR);

        assert_eq!(enemy_target(&open, 0).near_misses, 1, "the control shot");
        assert_eq!(
            enemy_target(&walled, 0).near_misses,
            0,
            "a shot the wall stopped counted as a near miss"
        );
    }

    #[test]
    fn the_enemy_hit_does_not_also_take_a_near_miss() {
        let arena = arena_with(
            &[LOW_WALL],
            Vec3::ZERO,
            &[ENEMY_SPAWN, BESIDE_SPAWN],
            &[TOWARD_PLAYER],
        );
        let mut arena = (*arena).clone();
        arena.covers = vec![SHIELDED, SECOND_SHIELDED];
        let mut sim = SearchlightSim::with_start(Arc::new(arena), cover_config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the first marker is free");
        sim.spawn_enemy(1, Grade::Experienced)
            .expect("the second marker is free");
        let in_cover = |position: Vec3| {
            [SHIELDED, SECOND_SHIELDED]
                .iter()
                .any(|cover| horizontal(position, *cover) < 1.0)
        };

        let reached = play_until(&mut sim, 300, &[0], 0.0, |sim| in_cover(enemy_at(sim, 0)));
        let held = horizontal(enemy_at(&sim, 1), BESIDE_SPAWN);
        let first_shot_count = enemy_target(&sim, 0).near_misses;
        let second_shot = fire_past(&sim, BESIDE_SPAWN, NEAR);
        tick_with(&mut sim, &second_shot);
        idle_for(&mut sim, 300);

        assert!(
            reached.is_some(),
            "the struck enemy stayed at {:?}",
            enemy_at(&sim, 0)
        );
        assert_eq!(first_shot_count, 0, "the struck enemy took a near miss");
        assert!(
            held < 0.5,
            "the first shot, which hit the other enemy, moved the experienced bystander"
        );
        assert!(
            in_cover(enemy_at(&sim, 1)),
            "the bystander did not run for cover on its second near miss: {:?}",
            enemy_at(&sim, 1)
        );
    }

    #[test]
    fn a_near_miss_count_starts_again_after_it_sends_an_enemy_to_cover() {
        let mut sim = cover_duel(Grade::Experienced, &[LOW_WALL]);
        let mut near_misses_after_shot = Vec::new();

        for _ in 0..3 {
            let at = enemy_at(&sim, 0);
            let shot = fire_past(&sim, at, NEAR);
            run_until_settled(&mut sim, &shot);
            near_misses_after_shot.push(enemy_target(&sim, 0).near_misses);
            idle_for(&mut sim, 10);
        }

        assert_eq!(near_misses_after_shot, [1, 0, 1]);
    }

    #[test]
    fn a_shot_that_strikes_a_wall_beside_an_enemy_is_a_near_miss() {
        // The shot ends on this box's face at about (-1.0, 1.9, 10.4), 1.3 m from the enemy.
        let beside = (Vec3::new(-1.6, 0.0, 10.4), Vec3::new(-0.8, 3.0, 10.8));
        let mut sim = cover_duel(Grade::Professional, &[LOW_WALL, beside]);

        let shot = fire_wide(&sim, NEAR);
        run_until_settled(&mut sim, &shot);
        let player = sim.player();
        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: player.eye_position(),
                direction: Vec3::new(player.yaw.sin(), 0.0, player.yaw.cos()),
                range: 50.0,
                ignore: Some(sim.player),
            },
        )
        .expect("the shot strikes the box");
        let reached = play(&mut sim, 300, &[], NEAR);

        assert_eq!(strike.tag, SurfaceTag::World);
        assert!(
            (10.3..10.6).contains(&strike.point.z),
            "the shot did not end on the box: {strike:?}"
        );
        assert!(
            reached.is_some(),
            "the professional stayed at {:?}",
            enemy_at(&sim, 0)
        );
    }

    #[test]
    fn a_dead_enemy_and_a_dummy_take_no_near_miss() {
        let mut arena =
            (*arena_with(&[LOW_WALL], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])).clone();
        arena.covers = vec![SHIELDED];
        // Within the radius of the shot but clear of its path.
        arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 11.5)];
        let mut sim = SearchlightSim::with_start(Arc::new(arena), cover_config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        sim.kill_enemy(0);
        tick_with(&mut sim, &SearchlightCommand::default());
        let shot = fire_wide(&sim, NEAR);

        tick_with(&mut sim, &shot);
        idle_for(&mut sim, 30);

        assert_eq!(sim.enemies_alive(), 0);
        assert_eq!(enemy_target(&sim, 0).near_misses, 0, "the dead enemy");
        assert_eq!(sim.targets[0].near_misses, 0, "the dummy");
    }

    #[test]
    fn the_near_miss_radius_sets_how_close_a_shot_must_pass() {
        let mut tight = cover_config();
        tight.enemy.near_miss_radius = 0.5;
        let mut wide = cover_config();
        wide.enemy.near_miss_radius = 5.0;
        let mut ignored = cover_duel_with(Grade::Professional, &[LOW_WALL], tight);
        let mut counted = cover_duel_with(Grade::Professional, &[LOW_WALL], wide);

        let ignored_at = play(&mut ignored, 300, &pulls(3), NEAR);
        let counted_at = play(&mut counted, 300, &pulls(3), FAR);

        assert!(
            counted_at.is_some(),
            "a 5 m radius did not count a shot 4 m wide"
        );
        assert_eq!(ignored_at, None, "a 0.5 m radius counted a shot 1 m wide");
    }
}

#[cfg(test)]
mod player_spread_tests {
    use moho_physics::CharacterCommand;

    use super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, set_eye_above_centre, test_config};

    /// Slow walking, so a long volley stays near where it began; ratios are of this speed.
    const WALK_SPEED: f32 = 1.0;

    /// Ticks walked before a volley so the speed and the spread have settled.
    const WARM_UP: usize = 10;

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        // These tests are about movement spread; rapid fire has its own tests.
        config.accuracy.per_shot = 0.0;
        config.accuracy.kick_per_shot = 0.0;
        config.move_settings.max_speed = WALK_SPEED;
        config.move_settings.friction = 100.0;
        // Enough to reach full speed in one tick, so a ratio is the one asked for from tick 1.
        config.move_settings.ground_accel = 1000.0;
        config
    }

    /// The player's horizontal speed in m/s.
    fn ground_speed(sim: &SearchlightSim) -> f32 {
        let velocity = sim.player().velocity;
        Vec3::new(velocity.x, 0.0, velocity.z).length()
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    /// Walks forward at `forward` of walking speed, with the trigger held or not.
    fn stride(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward,
                ..CharacterCommand::default()
            },
            fire,
            simple,
            ..SearchlightCommand::default()
        }
    }

    fn walk(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&stride(forward, false, false), DT);
        }
    }

    /// Holds the trigger while walking at `forward` until `count` rounds have left; returns each
    /// round's direction as `(x, y)` tangents off the view direction (+Z).
    fn volley(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<(f32, f32)> {
        let command = stride(forward, true, false);
        let mut offsets = Vec::new();
        for _ in 0..count * 10 {
            sim.tick(&command, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                offsets.push((velocity.x / velocity.z, velocity.y / velocity.z));
                if offsets.len() == count {
                    break;
                }
            }
        }
        assert_eq!(offsets.len(), count, "the volley ran out of ticks");
        offsets
    }

    fn rms(offsets: &[(f32, f32)]) -> f32 {
        let sum: f32 = offsets.iter().map(|(a, b)| a * a + b * b).sum();
        (sum / offsets.len() as f32).sqrt()
    }

    fn farthest(offsets: &[(f32, f32)]) -> f32 {
        offsets.iter().map(|(a, b)| a.hypot(*b)).fold(0.0, f32::max)
    }

    /// The rms radius of a disc of radius `radius` drawn uniformly.
    fn disc_rms(radius: f32) -> f32 {
        radius / 2.0_f32.sqrt()
    }

    #[test]
    fn a_settled_shot_leaves_exactly_along_the_view() {
        let mut sim = sim_with(config());

        let offsets = volley(&mut sim, 0.0, 5);

        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
        assert_eq!(sim.player_spread(), 0.0);
    }

    #[test]
    fn the_speed_ratio_sets_the_player_spread() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let rows = [("standing", 0.0), ("half speed", 0.5), ("walking", 1.0)];

        for (row, ratio) in rows {
            let mut sim = sim_with(config.clone());
            walk(&mut sim, ratio, WARM_UP);

            let reached = ground_speed(&sim);
            let spread = sim.player_spread();

            assert!(
                (reached - ratio * WALK_SPEED).abs() < 1e-3,
                "{row}: the fixture reached {reached} m/s, not {} m/s",
                ratio * WALK_SPEED
            );
            assert!(
                (spread - walk_spread * ratio).abs() <= walk_spread * 0.01,
                "{row}: spread {spread}, expected {}",
                walk_spread * ratio
            );
        }
    }

    #[test]
    fn walking_shots_land_wider_than_half_speed_and_half_speed_wider_than_standing() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let group_at = |forward: f32| {
            let mut sim = sim_with(config.clone());
            walk(&mut sim, forward, WARM_UP);
            volley(&mut sim, forward, 50)
        };

        let standing = group_at(0.0);
        let half = group_at(0.5);
        let walking = group_at(1.0);

        assert_eq!(rms(&standing), 0.0, "standing: shots left the crosshair");
        for (row, group, spread) in [
            ("half speed", &half, walk_spread * 0.5),
            ("walking", &walking, walk_spread),
        ] {
            let expected = disc_rms(spread.tan());
            assert!(
                (0.7 * expected..1.3 * expected).contains(&rms(group)),
                "{row}: rms {} outside the band around {expected}",
                rms(group)
            );
            assert!(
                farthest(group) <= spread.tan() * 1.001,
                "{row}: a shot left the cone, {} past {}",
                farthest(group),
                spread.tan()
            );
        }
        assert!(
            rms(&half) < rms(&walking),
            "half speed {} is not narrower than walking {}",
            rms(&half),
            rms(&walking)
        );
    }

    #[test]
    fn a_walking_group_centres_on_the_crosshair() {
        let config = config();
        let radius = config.accuracy.walk_spread.tan();
        let mut sim = sim_with(config);
        walk(&mut sim, 1.0, WARM_UP);

        let offsets = volley(&mut sim, 1.0, 200);

        let count = offsets.len() as f32;
        let mean_a = offsets.iter().map(|o| o.0).sum::<f32>() / count;
        let mean_b = offsets.iter().map(|o| o.1).sum::<f32>() / count;
        assert!(
            mean_a.abs() < 0.25 * radius,
            "mean across {mean_a} of {radius}"
        );
        assert!(mean_b.abs() < 0.25 * radius, "mean up {mean_b} of {radius}");
        assert!(farthest(&offsets) > 0.5 * radius, "the group is not spread");
    }

    #[test]
    fn a_shot_after_stopping_and_settling_is_exact() {
        let config = config();
        let settle_ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
        let mut sim = sim_with(config);
        walk(&mut sim, 1.0, WARM_UP);
        let walking = sim.player_spread();

        walk(&mut sim, 0.0, settle_ticks / 2);
        let midway = sim.player_spread();
        walk(&mut sim, 0.0, settle_ticks / 2 + 3);
        let settled = sim.player_spread();
        let offsets = volley(&mut sim, 0.0, 5);

        assert!(walking > 0.0, "walking opened no spread");
        assert!(midway > 0.0 && midway < walking, "{midway} of {walking}");
        assert_eq!(settled, 0.0);
        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
    }

    #[test]
    fn simple_and_simulated_shots_both_scatter_while_walking() {
        let mut config = config();
        config.move_settings.max_speed = 0.1;
        set_eye_above_centre(&mut config, 0.25);
        let walk_spread = config.accuracy.walk_spread;
        // The dummy's torso is 0.4 m wide and 0.7 m tall around the eye, so at 5 m the whole
        // cone (radius 0.15 m at the shipped spread) lands on its front face.
        let hitscan_group = |forward: f32| {
            let mut sim = SearchlightSim::new(
                long_floor(),
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 5.0)],
                config.clone(),
            );
            walk(&mut sim, forward, WARM_UP);
            let command = stride(forward, true, true);
            let (mut fired, mut offsets) = (0, Vec::new());
            for _ in 0..500 {
                sim.tick(&command, DT);
                let eye = sim.player_eye();
                for feedback in sim.drain_feedback() {
                    match feedback {
                        Feedback::Fired => fired += 1,
                        Feedback::Hit { point, .. } => {
                            // The ray runs from the eye along the shot, so the hit point's
                            // offset over its depth is the shot's tangent off +Z, exactly.
                            let depth = point.z - eye.z;
                            offsets.push(((point.x - eye.x) / depth, (point.y - eye.y) / depth));
                        }
                        _ => {}
                    }
                }
                if fired == 50 {
                    break;
                }
            }
            (fired, offsets)
        };
        let mut simulated = sim_with(config.clone());
        walk(&mut simulated, 1.0, WARM_UP);

        let (standing_fired, standing) = hitscan_group(0.0);
        let (walking_fired, walking) = hitscan_group(1.0);
        let rounds = volley(&mut simulated, 1.0, 50);

        assert_eq!(standing_fired, 50);
        assert_eq!(
            standing.len(),
            50,
            "a settled hitscan shot missed the dummy"
        );
        assert!(rms(&standing) < 1e-4, "standing: {}", rms(&standing));
        assert_eq!(walking_fired, 50);
        assert_eq!(walking.len(), 50, "a walking shot left the torso's face");
        let full = disc_rms(walk_spread.tan());
        for (model, group) in [("Simple", &walking), ("simulated", &rounds)] {
            assert!(
                (0.7 * full..1.3 * full).contains(&rms(group)),
                "{model}: rms {} outside the band around {full}",
                rms(group)
            );
        }
        assert!(
            farthest(&walking) <= walk_spread.tan() * 1.001,
            "a Simple shot left the cone: {}",
            farthest(&walking)
        );
    }

    #[test]
    fn walking_and_firing_replays_land_every_round_in_the_same_place() {
        let run = || {
            let mut sim = sim_with(config());
            walk(&mut sim, 1.0, WARM_UP);
            volley(&mut sim, 1.0, 40)
        };

        let first = run();
        let second = run();

        assert_eq!(first, second);
        assert!(
            first.iter().any(|&offset| offset != first[0]),
            "no scatter to compare"
        );
    }

    #[test]
    fn a_settled_shot_consumes_no_randomness() {
        let walking_group = |settled_shots: usize| {
            let mut sim = sim_with(config());
            if settled_shots > 0 {
                volley(&mut sim, 0.0, settled_shots);
            }
            walk(&mut sim, 1.0, WARM_UP);
            volley(&mut sim, 1.0, 20)
        };

        let after_standing_shots = walking_group(5);
        let fresh = walking_group(0);

        assert_eq!(after_standing_shots, fresh);
        assert!(rms(&fresh) > 0.0, "walking did not scatter");
    }

    #[test]
    fn restart_clears_the_player_spread() {
        let mut sim = sim_with(config());
        walk(&mut sim, 1.0, WARM_UP);
        let walking = sim.player_spread();
        volley(&mut sim, 1.0, 7);
        sim.kill_player();
        let restart = SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&restart, DT);
        let after = sim.player_spread();
        walk(&mut sim, 1.0, WARM_UP);
        let restarted = volley(&mut sim, 1.0, 20);

        let mut fresh = sim_with(config());
        walk(&mut fresh, 1.0, WARM_UP);
        let expected = volley(&mut fresh, 1.0, 20);
        assert!(walking > 0.0, "walking opened no spread");
        assert_eq!(after, 0.0);
        assert_eq!(restarted, expected, "the draws start over with the sim");
        assert!(rms(&expected) > 0.0, "walking did not scatter");
    }

    #[test]
    fn the_players_shots_leave_the_enemy_spread_draws_untouched() {
        let enemy_outcomes = |fire: bool| {
            let arena = crate::test_support::arena_with(
                &[],
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 10.0)],
                &[Vec3::new(0.0, 0.0, 6.0)],
            );
            let mut config = config();
            config.body = BodyProfile {
                max_health: 1_000_000,
                head_status: 1_000_000,
                arm_status: 1_000_000,
                leg_status: 1_000_000,
            };
            config.enemy.aim_error = 0.05;
            config.enemy.damage = 1;
            config.move_settings.max_speed = 4.0;
            let mut sim = SearchlightSim::start(arena, config);
            let (mut enemy_fired, mut player_hit) = (Vec::new(), Vec::new());
            for tick in 0..300 {
                // Turned about on the first tick, then walking and shooting away from the enemy.
                let mut command = stride(1.0, fire, false);
                if tick == 0 {
                    command.movement.yaw_delta = std::f32::consts::PI;
                }
                sim.tick(&command, DT);
                for feedback in sim.drain_feedback() {
                    match feedback {
                        Feedback::EnemyFired { .. } => enemy_fired.push(tick),
                        Feedback::PlayerHit { .. } => player_hit.push(tick),
                        _ => {}
                    }
                }
            }
            (enemy_fired, player_hit)
        };

        let silent = enemy_outcomes(false);
        let shooting = enemy_outcomes(true);

        assert_eq!(shooting, silent);
        assert!(!silent.0.is_empty(), "the enemy never fired");
        assert!(!silent.1.is_empty(), "no enemy shot was on target");
        assert!(
            silent.1.len() < silent.0.len(),
            "no enemy shot was off target"
        );
    }

    #[test]
    fn a_sim_that_cannot_walk_reads_a_standing_player_as_settled() {
        let mut config = config();
        config.move_settings.max_speed = 0.0;
        let mut sim = sim_with(config);

        walk(&mut sim, 0.0, WARM_UP);
        let spread = sim.player_spread();
        let offsets = volley(&mut sim, 0.0, 5);

        assert_eq!(sim.max_speed(), 0.0);
        assert_eq!(spread, 0.0);
        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
    }

    #[test]
    fn a_walking_shot_looking_straight_up_or_down_stays_in_the_cone_of_the_view() {
        for (row, pitch) in [("up", 3.0), ("down", -3.0)] {
            let mut sim = sim_with(config());
            let mut look = stride(1.0, false, false);
            look.movement.pitch_delta = pitch;
            sim.tick(&look, DT);
            walk(&mut sim, 1.0, WARM_UP);
            let command = stride(1.0, true, false);
            let mut shots = 0;

            for _ in 0..60 {
                sim.tick(&command, DT);
                if !sim.drain_feedback().contains(&Feedback::Fired) {
                    continue;
                }
                shots += 1;
                let state = sim.player();
                let view = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
                let shot = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;

                assert!(shot.is_finite() && shot.length() > 0.0, "{row}: {shot:?}");
                let angle = shot.normalize().dot(view).clamp(-1.0, 1.0).acos();
                assert!(
                    angle <= sim.player_spread() + 1e-4,
                    "{row}: {angle} rad off the view, spread {}",
                    sim.player_spread()
                );
            }
            assert!(shots >= 5, "{row}: only {shots} shots fired");
        }
    }

    #[test]
    fn the_speed_ratio_comes_from_ground_speed_over_the_unleaned_walking_speed() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let lean_factor = config.lean.speed_factor;
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let lean_walk = SearchlightCommand {
            lean: Some(LeanSide::Left),
            ..stride(1.0, false, false)
        };
        let rows = [
            (
                "a jump from standing reads walking while airborne",
                jump,
                4,
                1.0,
            ),
            (
                "a lean-walk reads the lean's speed factor",
                lean_walk,
                40,
                lean_factor,
            ),
        ];

        for (row, command, ticks, ratio) in rows {
            let mut sim = sim_with(config.clone());
            // A fresh spawn is not grounded until its first move, so it cannot jump yet.
            sim.tick(&SearchlightCommand::default(), DT);

            for _ in 0..ticks {
                sim.tick(&command, DT);
            }

            let spread = sim.player_spread();
            assert!(
                (spread - walk_spread * ratio).abs() <= walk_spread * 0.02,
                "{row}: spread {spread}, expected {}",
                walk_spread * ratio
            );
        }
    }

    #[test]
    fn a_shot_on_the_first_tick_of_a_jump_or_a_walk_leaves_in_the_cone_the_crosshair_showed() {
        let fire_and = |movement: CharacterCommand| SearchlightCommand {
            movement,
            fire: true,
            ..SearchlightCommand::default()
        };
        let rows = [
            (
                "jump",
                CharacterCommand {
                    jump: true,
                    ..CharacterCommand::default()
                },
            ),
            (
                "walk",
                CharacterCommand {
                    forward: 1.0,
                    ..CharacterCommand::default()
                },
            ),
        ];

        for (row, movement) in rows {
            let mut sim = sim_with(config());
            walk(&mut sim, 0.0, WARM_UP);
            let shown = sim.player_spread();
            sim.drain_feedback();

            sim.tick(&fire_and(movement), DT);

            assert_eq!(shown, 0.0, "{row}: settled before the shot");
            assert!(
                sim.drain_feedback().contains(&Feedback::Fired),
                "{row}: the rifle fired"
            );
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            assert_eq!(
                (velocity.x / velocity.z, velocity.y / velocity.z),
                (0.0, 0.0),
                "{row}: the shot left outside the settled cone"
            );
            assert!(
                sim.player_spread() > 0.0,
                "{row}: the move opens the next shot"
            );
        }
    }
}

#[cfg(test)]
mod group_tests {
    use std::f32::consts::PI;

    use moho_physics::CharacterCommand;

    use super::*;
    use crate::test_support::{
        DT, arena_with, mag, rifle_from, set_eye_above_centre, sim_with_groups, test_config,
    };

    const ROOKIES: [Grade; 3] = [Grade::Rookie; 3];
    const EXPERIENCED: [Grade; 3] = [Grade::Experienced; 3];

    /// Where the group of three stands in most scenes: ten metres north of the origin.
    const GROUP_MARKER: Vec3 = Vec3::new(0.0, 0.0, 10.0);

    /// Where a patrol route waypoint far behind the group faces it away from the south.
    const BEHIND_GROUP: Vec3 = Vec3::new(0.0, 0.0, 25.0);

    /// A rifle with no spread, an eye at head height, and enemies that stand where they are.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        set_eye_above_centre(&mut config, 0.72);
        config.enemy.patrol_speed = 0.5;
        config
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn god() -> SearchlightCommand {
        SearchlightCommand {
            god_mode: true,
            ..SearchlightCommand::default()
        }
    }

    fn flat(a: Vec3, b: Vec3) -> f32 {
        Vec2::new(a.x - b.x, a.z - b.z).length()
    }

    fn brain_of(sim: &SearchlightSim, enemy: usize) -> Brain {
        sim.targets[sim.dummy_count + enemy]
            .enemy
            .expect("the target is an enemy")
            .brain
    }

    fn position_of(sim: &SearchlightSim, enemy: usize) -> Vec3 {
        sim.enemy_state(enemy)
            .unwrap_or_else(|| panic!("enemy {enemy} is not alive"))
            .position
    }

    fn is_patrolling(brain: Brain) -> bool {
        matches!(brain, Brain::Patrol { .. })
    }

    /// How far enemy `enemy` has to turn, in radians, to face the floor point `toward`.
    fn facing_gap(sim: &SearchlightSim, enemy: usize, toward: Vec3) -> f32 {
        let state = sim
            .enemy_state(enemy)
            .unwrap_or_else(|| panic!("enemy {enemy} is not alive"));
        let wanted = (toward.x - state.position.x).atan2(toward.z - state.position.z);
        ((wanted - state.yaw + PI).rem_euclid(2.0 * PI) - PI).abs()
    }

    fn gaps_to(sim: &SearchlightSim, count: usize, toward: Vec3) -> Vec<f32> {
        (0..count)
            .map(|enemy| facing_gap(sim, enemy, toward))
            .collect()
    }

    /// Asserts enemy `enemy` is chasing `spot` and has turned at least half a radian toward it
    /// since its gap was `before`.
    fn assert_turned_toward(sim: &SearchlightSim, enemy: usize, spot: Vec3, before: f32) {
        let brain = brain_of(sim, enemy);
        let after = facing_gap(sim, enemy, spot);
        assert!(
            matches!(brain, Brain::Chase { last_seen, .. } if flat(last_seen, spot) < 1.0),
            "enemy {enemy} should chase {spot:?}: {brain:?}"
        );
        assert!(
            after < before - 0.5,
            "enemy {enemy} faced {before} rad off {spot:?} and now {after}"
        );
    }

    /// Ticks `sim` once with `first` and then `ticks - 1` times with `rest`; returns all the
    /// feedback, in order.
    fn play(
        sim: &mut SearchlightSim,
        first: &SearchlightCommand,
        rest: &SearchlightCommand,
        ticks: usize,
    ) -> Vec<Feedback> {
        let mut all = Vec::new();
        for tick in 0..ticks {
            sim.tick(if tick == 0 { first } else { rest }, DT);
            all.extend(sim.drain_feedback());
        }
        all
    }

    fn hits(feedback: &[Feedback]) -> Vec<u16> {
        feedback
            .iter()
            .filter_map(|feedback| match feedback {
                Feedback::Hit { target, .. } => Some(*target),
                _ => None,
            })
            .collect()
    }

    fn enemy_shots(feedback: &[Feedback]) -> usize {
        feedback
            .iter()
            .filter(|feedback| matches!(feedback, Feedback::EnemyFired { .. }))
            .count()
    }

    /// A trigger pull with the player turned to pass `wide` metres to the -x side of the floor
    /// point `at`.
    fn aimed_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
        let from = sim.player().position;
        let distance = flat(at, from);
        let bearing = (at.x - from.x).atan2(at.z - from.z) - (wide / distance).asin();
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: bearing - sim.player().yaw,
                ..CharacterCommand::default()
            },
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    /// A trigger pull with the player turned right round, away from everything north of him.
    fn aimed_away(simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: PI,
                ..CharacterCommand::default()
            },
            fire: true,
            simple,
            ..SearchlightCommand::default()
        }
    }

    /// The player 28 m south of a group of `grades` that cannot see five metres and is well out
    /// of earshot of him.
    const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -18.0);

    fn far_sim(grades: &[Grade], seed: u64) -> SearchlightSim {
        let mut config = config();
        config.enemy.sight_range = 5.0;
        config.enemy.seed = seed;
        let arena = arena_with(&[], FAR_PLAYER, &[GROUP_MARKER], &[BEHIND_GROUP]);
        sim_with_groups(arena, config, &[(0, grades)])
    }

    /// The player at the origin, ten metres from a group that cannot see five metres.
    fn near_sim(grades: &[Grade]) -> SearchlightSim {
        let mut config = config();
        config.enemy.sight_range = 5.0;
        let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
        sim_with_groups(arena, config, &[(0, grades)])
    }

    /// The player at the south-east, and a wall across the way to a group of three whose only
    /// line of sight to him is a 0.5 m slit that one member, the one on the marker, looks
    /// through. Without `slit` the wall is whole and nobody sees him.
    const SLIT_PLAYER: Vec3 = Vec3::new(8.0, 0.0, 0.0);

    /// A waypoint 1.5 m from the marker along the line to [`SLIT_PLAYER`]: the group faces it at
    /// the start, so the member on the marker looks through the slit at the player.
    const TOWARD_SLIT_PLAYER: Vec3 = Vec3::new(0.94, 0.0, 8.83);

    fn slit_sim(slit: bool) -> SearchlightSim {
        slit_scene(slit, TOWARD_SLIT_PLAYER, 0.5)
    }

    /// The slit scene with the group facing `waypoint` at the start and patrolling at `speed`.
    fn slit_scene(slit: bool, waypoint: Vec3, speed: f32) -> SearchlightSim {
        let mut config = config();
        config.enemy.patrol_speed = speed;
        let walls: Vec<(Vec3, Vec3)> = if slit {
            vec![
                (Vec3::new(-30.0, 0.0, 7.3), Vec3::new(1.83, 4.0, 7.5)),
                (Vec3::new(2.33, 0.0, 7.3), Vec3::new(6.5, 4.0, 7.5)),
            ]
        } else {
            vec![(Vec3::new(-30.0, 0.0, 7.3), Vec3::new(6.5, 4.0, 7.5))]
        };
        let arena = arena_with(&walls, SLIT_PLAYER, &[GROUP_MARKER], &[waypoint]);
        sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
    }

    #[test]
    fn a_member_seeing_the_player_turns_the_other_two_toward_the_player_within_a_second() {
        let mut sim = slit_sim(true);
        let mut walled = slit_sim(false);
        let on_the_marker = position_of(&sim, 0);
        let mut engaged_ever = [false; 3];

        for _ in 0..60 {
            sim.tick(&god(), DT);
            walled.tick(&god(), DT);
            for (member, engaged) in engaged_ever.iter_mut().enumerate() {
                *engaged |= matches!(brain_of(&sim, member), Brain::Engage { .. });
            }
        }

        assert!(
            flat(on_the_marker, GROUP_MARKER) < 1e-3,
            "member 0 stands on the marker, the one that can see through the slit: {on_the_marker:?}"
        );
        for (member, &engaged) in engaged_ever.iter().enumerate().skip(1) {
            // The group faces the player already, so the others are told by their chase.
            let brain = brain_of(&sim, member);
            assert!(
                matches!(brain, Brain::Chase { last_seen, .. } if flat(last_seen, SLIT_PLAYER) < 1.0),
                "member {member} should chase the player: {brain:?}"
            );
            assert!(!engaged, "member {member} must not see the player itself");
        }
        for member in 0..3 {
            assert!(
                is_patrolling(brain_of(&walled, member)),
                "with the wall whole nobody sees the player, so nobody wakes: member {member}"
            );
        }
    }

    #[test]
    fn a_member_with_the_player_behind_it_does_not_wake_its_group() {
        let mut behind = slit_scene(true, BEHIND_GROUP, 0.0);
        let mut facing = slit_scene(true, TOWARD_SLIT_PLAYER, 0.0);
        let mut behind_left_patrol = false;

        for _ in 0..60 {
            behind.tick(&god(), DT);
            facing.tick(&god(), DT);
            behind_left_patrol |= (0..3).any(|member| !is_patrolling(brain_of(&behind, member)));
        }

        assert!(
            !behind_left_patrol,
            "the member on the marker has a clear line to the player but faces away from him"
        );
        assert!(
            (0..3).all(|member| !is_patrolling(brain_of(&facing, member))),
            "the same scene with the group facing the player wakes it, so the line is clear"
        );
    }

    #[test]
    fn an_alerted_member_out_of_sight_walks_to_the_last_seen_position() {
        let mut sim = slit_sim(true);
        let start: Vec<f32> = (0..3)
            .map(|member| flat(position_of(&sim, member), SLIT_PLAYER))
            .collect();

        // Once round the wall's end a member sees the player and engages, as a chase does, so
        // the chase toward the last seen position is checked on every tick it lasts.
        let mut chased_the_last_seen = [false; 3];
        for _ in 0..180 {
            sim.tick(&god(), DT);
            for (member, chased) in chased_the_last_seen.iter_mut().enumerate() {
                *chased |= matches!(
                    brain_of(&sim, member),
                    Brain::Chase { last_seen, .. } if flat(last_seen, SLIT_PLAYER) < 1.0
                );
            }
        }

        for (member, &was) in start.iter().enumerate().skip(1) {
            let now = flat(position_of(&sim, member), SLIT_PLAYER);
            assert!(
                now < was - 2.0,
                "member {member} was {was} m from the player and is {now} m"
            );
            assert!(
                chased_the_last_seen[member],
                "member {member} never chased the last seen position: {:?}",
                brain_of(&sim, member)
            );
        }
    }

    #[test]
    fn a_non_lethal_hit_on_one_member_turns_the_other_two_within_a_second() {
        let mut sim = far_sim(&ROOKIES, 7);
        let mut quiet = far_sim(&ROOKIES, 7);
        let before = gaps_to(&sim, 3, FAR_PLAYER);
        let shot = aimed_past(&sim, GROUP_MARKER, 0.0);

        let feedback = play(&mut sim, &shot, &idle(), 60);
        play(&mut quiet, &idle(), &idle(), 60);

        let struck = hits(&feedback);
        assert_eq!(struck.len(), 1, "one round, one hit: {feedback:?}");
        let struck = usize::from(struck[0]);
        assert_eq!(sim.enemy_body(struck).map(Body::is_dead), Some(false));
        for member in (0..3).filter(|&member| member != struck) {
            assert_turned_toward(&sim, member, FAR_PLAYER, before[member]);
        }
        for member in 0..3 {
            assert!(
                is_patrolling(brain_of(&quiet, member)),
                "nothing happens to a group left alone: member {member}"
            );
        }
    }

    #[test]
    fn near_misses_reaching_the_grade_count_turn_the_other_two_within_a_second() {
        // Member 0 is Experienced, which counts two near misses; the rookies count none.
        let grades = [Grade::Experienced, Grade::Rookie, Grade::Rookie];
        let mut once = far_sim(&grades, 7);
        let mut twice = far_sim(&grades, 7);
        let mut rookies = far_sim(&ROOKIES, 7);
        let before = gaps_to(&twice, 3, FAR_PLAYER);
        let shot = aimed_past(&twice, GROUP_MARKER, 0.6);
        // The first pull turns the player onto the bearing; the second fires along it unturned.
        let again = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        let mut feedback = Vec::new();
        for tick in 0..60 {
            let pull = |at: &[usize]| match tick {
                0 if at.contains(&0) => shot,
                _ if at.contains(&tick) => again,
                _ => idle(),
            };
            once.tick(&pull(&[0]), DT);
            twice.tick(&pull(&[0, 8]), DT);
            rookies.tick(&pull(&[0, 8]), DT);
            feedback.extend(twice.drain_feedback());
            feedback.extend(rookies.drain_feedback());
            once.drain_feedback();
        }

        assert!(hits(&feedback).is_empty(), "the rounds pass every body");
        for (member, &gap) in before.iter().enumerate().skip(1) {
            assert!(
                is_patrolling(brain_of(&once, member)),
                "one near miss is short of Experienced's two: member {member}"
            );
            assert_turned_toward(&twice, member, FAR_PLAYER, gap);
        }
        for member in 0..3 {
            assert!(
                is_patrolling(brain_of(&rookies, member)),
                "rookies never count near misses, so two shots wake nobody: member {member}"
            );
        }
    }

    #[test]
    fn a_player_shot_within_hearing_range_turns_a_sleeping_group_toward_the_player() {
        for simple in [false, true] {
            let mut sim = near_sim(&EXPERIENCED);
            let mut quiet = near_sim(&EXPERIENCED);
            let before = gaps_to(&sim, 3, Vec3::ZERO);

            let feedback = play(&mut sim, &aimed_away(simple), &idle(), 60);
            play(&mut quiet, &idle(), &idle(), 60);

            assert!(
                hits(&feedback).is_empty(),
                "simple {simple}: the shot hits nothing"
            );
            for (member, &gap) in before.iter().enumerate() {
                assert_turned_toward(&sim, member, Vec3::ZERO, gap);
                assert!(
                    is_patrolling(brain_of(&quiet, member)),
                    "simple {simple}: a group nobody fires near stays asleep: member {member}"
                );
            }
        }
    }

    #[test]
    fn a_shot_is_heard_through_a_wall_by_straight_line_distance() {
        let wall = [(Vec3::new(-30.0, 0.0, 4.0), Vec3::new(6.5, 4.0, 4.2))];
        let build = || {
            let mut config = config();
            config.enemy.sight_range = 5.0;
            let arena = arena_with(&wall, Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
            sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
        };
        let mut sim = build();
        let mut quiet = build();
        let before = gaps_to(&sim, 3, Vec3::ZERO);

        play(&mut sim, &aimed_away(false), &idle(), 60);
        play(&mut quiet, &idle(), &idle(), 60);

        for (member, &gap) in before.iter().enumerate() {
            assert_turned_toward(&sim, member, Vec3::ZERO, gap);
            assert!(
                is_patrolling(brain_of(&quiet, member)),
                "without the shot the group sleeps on: member {member}"
            );
        }
    }

    /// Group A at the marker ten metres north of the player, who is in its sight, and group B
    /// twenty-six metres north, out of the player's sight but within 20 m of A's members.
    /// A faces the player and B faces away.
    const AT_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, 10.0);
    const BEHIND_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, 26.0);

    fn two_group_sim(group_b: bool, aim_error: f32) -> SearchlightSim {
        let mut config = config();
        config.enemy.sight_range = 15.0;
        config.enemy.aim_error = aim_error;
        let route = [Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 40.0)];
        let arena = arena_with(&[], Vec3::ZERO, &[AT_THE_FIGHT, BEHIND_THE_FIGHT], &route);
        if group_b {
            sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)])
        } else {
            sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
        }
    }

    #[test]
    fn an_enemy_shot_wakes_a_group_in_earshot_toward_the_shooter() {
        let mut sim = two_group_sim(true, 0.0);
        let before = gaps_to(&sim, 6, AT_THE_FIGHT);

        let feedback = play(&mut sim, &god(), &god(), 120);

        assert!(
            enemy_shots(&feedback) >= 3,
            "group A should be shooting at the player: {feedback:?}"
        );
        for (member, &gap) in before.iter().enumerate().skip(3) {
            let brain = brain_of(&sim, member);
            assert!(
                matches!(
                    brain,
                    Brain::Chase { last_seen, .. }
                        if flat(last_seen, AT_THE_FIGHT) < 2.5 && flat(last_seen, Vec3::ZERO) > 8.0
                ),
                "member {member} should head for the shooter, not the player: {brain:?}"
            );
            assert!(
                facing_gap(&sim, member, AT_THE_FIGHT) < gap - 0.5,
                "member {member} still faces away from the fight"
            );
        }
    }

    /// The player 20 m south of a group of three, which shoots back, and a second group
    /// far north, out of earshot of every shot and out of sight.
    const PLAYER_IN_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, -20.0);
    const NEAR_GROUP: Vec3 = Vec3::new(0.0, 0.0, -8.0);
    const FAR_GROUP: Vec3 = Vec3::new(0.0, 0.0, 22.0);

    #[test]
    fn a_group_beyond_hearing_range_keeps_its_patrol_through_a_fight() {
        let mut config = config();
        config.enemy.patrol_speed = 0.0;
        let arena = arena_with(
            &[],
            PLAYER_IN_THE_FIGHT,
            &[NEAR_GROUP, FAR_GROUP],
            &[Vec3::new(0.0, 0.0, -14.0)],
        );
        let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)]);
        let shot = aimed_past(&sim, NEAR_GROUP, 0.0);
        let mut feedback = Vec::new();
        let mut far_patrolling = Vec::new();

        for tick in 0..180 {
            let mut command = if tick == 0 || tick == 8 { shot } else { idle() };
            command.god_mode = true;
            sim.tick(&command, DT);
            feedback.extend(sim.drain_feedback());
            far_patrolling.push((3..6).all(|member| is_patrolling(brain_of(&sim, member))));
        }

        assert!(!hits(&feedback).is_empty(), "the player hit the near group");
        assert!(
            enemy_shots(&feedback) >= 5,
            "the near group shot back: {feedback:?}"
        );
        assert!(
            far_patrolling.iter().all(|&patrolling| patrolling),
            "the far group left its patrol on tick {:?}",
            far_patrolling.iter().position(|&patrolling| !patrolling)
        );
    }

    /// Group A ten metres from the player, who is in its sight, and group B 25 m from him,
    /// out of his sight but within 20 m of A. Enemies shoot only after `reaction` ticks.
    fn sighting_sim(reaction: u32) -> SearchlightSim {
        let mut config = config();
        config.enemy.sight_range = 15.0;
        config.enemy.patrol_speed = 0.0;
        config.enemy.reaction_ticks = reaction;
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[AT_THE_FIGHT, Vec3::new(0.0, 0.0, 25.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)])
    }

    #[test]
    fn a_sighting_by_group_a_leaves_group_b_patrolling() {
        let mut silent = sighting_sim(100_000);
        let mut shooting = sighting_sim(3);
        let mut a_engaged = false;
        let mut b_left_patrol = false;

        for _ in 0..150 {
            silent.tick(&god(), DT);
            a_engaged |=
                (0..3).any(|member| matches!(brain_of(&silent, member), Brain::Engage { .. }));
            b_left_patrol |= (3..6).any(|member| !is_patrolling(brain_of(&silent, member)));
            shooting.tick(&god(), DT);
        }

        assert!(a_engaged, "group A sees the player and engages");
        assert!(!b_left_patrol, "group B woke although nobody fired");
        assert!(
            (3..6).all(|member| !is_patrolling(brain_of(&shooting, member))),
            "the same scene with A firing does wake B, so B's patrol above was a result"
        );
    }

    fn wake_ticks(seed: u64) -> [Option<usize>; 3] {
        let mut sim = far_sim(&ROOKIES, seed);
        let shot = aimed_past(&sim, GROUP_MARKER, 0.0);
        let mut woke = [None; 3];
        let quiet = idle();
        for tick in 0..120 {
            sim.tick(if tick == 0 { &shot } else { &quiet }, DT);
            for (member, at) in woke.iter_mut().enumerate() {
                if at.is_none() && matches!(brain_of(&sim, member), Brain::Chase { .. }) {
                    *at = Some(tick);
                }
            }
        }
        woke
    }

    fn trace(seed: u64) -> Vec<(Vec<Brain>, Vec<Wake>)> {
        let mut sim = far_sim(&ROOKIES, seed);
        let shot = aimed_past(&sim, GROUP_MARKER, 0.0);
        let quiet = idle();
        (0..90)
            .map(|tick| {
                sim.tick(if tick == 0 { &shot } else { &quiet }, DT);
                let brains = (0..3).map(|member| brain_of(&sim, member)).collect();
                let wake = sim
                    .groups
                    .get(GroupId(0))
                    .expect("the group stands")
                    .wake
                    .clone();
                (brains, wake)
            })
            .collect()
    }

    #[test]
    fn the_same_seed_and_commands_wake_the_same_members_on_the_same_ticks() {
        let first = trace(7);
        let second = trace(7);
        let woke = wake_ticks(7);
        let across_seeds: Vec<[Option<usize>; 3]> = (1..=8).map(wake_ticks).collect();

        assert_eq!(first, second);
        assert_eq!(woke, wake_ticks(7));
        assert!(
            first
                .iter()
                .any(|(_, wake)| wake.iter().any(|w| matches!(w, Wake::WakingIn(_)))),
            "the scene wakes the group by a stagger"
        );
        assert!(
            across_seeds.windows(2).any(|pair| pair[0] != pair[1]),
            "the seed sets the delays: {across_seeds:?}"
        );
    }

    #[test]
    fn adding_a_group_leaves_enemy_aim_spread_draws_unchanged() {
        let mut one = two_group_sim(false, 0.05);
        let mut two = two_group_sim(true, 0.05);

        play(&mut one, &god(), &god(), 100);
        play(&mut two, &god(), &god(), 100);

        let fresh_spread = SimRng::new(7, SPREAD_STREAM);
        let fresh_group = SimRng::new(7, StreamId::named("searchlight.group_tactics"));
        assert_ne!(one.rng, fresh_spread, "the enemies aimed and drew spread");
        assert_eq!(
            one.rng, two.rng,
            "the second group changed the spread draws"
        );
        assert_ne!(
            two.group_rng, fresh_group,
            "the second group drew its wake delays"
        );
        assert_ne!(one.group_rng, two.group_rng);
    }

    #[test]
    fn a_group_with_too_few_clear_formation_points_spawns_nobody() {
        let closet = [
            (Vec3::new(-1.2, 0.0, 8.8), Vec3::new(-0.8, 3.0, 11.2)),
            (Vec3::new(0.8, 0.0, 8.8), Vec3::new(1.2, 3.0, 11.2)),
            (Vec3::new(-1.2, 0.0, 8.8), Vec3::new(1.2, 3.0, 9.2)),
            (Vec3::new(-1.2, 0.0, 10.8), Vec3::new(1.2, 3.0, 11.2)),
        ];
        let open = Vec3::new(12.0, 0.0, 10.0);
        let arena = arena_with(&closet, Vec3::ZERO, &[GROUP_MARKER, open], &[BEHIND_GROUP]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

        let walled = sim.spawn_group(0, &[Grade::Experienced; 2]);
        let too_many = sim.spawn_group(1, &[Grade::Experienced; 10]);
        let after_failures = (sim.enemy_count(), sim.enemies_alive(), sim.groups.len());
        let open_group = sim.spawn_group(1, &[Grade::Experienced; 2]);

        assert_eq!(walled, Err(SpawnError::NoRoomForGroup { marker: 0 }));
        assert_eq!(
            too_many,
            Err(SpawnError::NoRoomForGroup { marker: 1 }),
            "the marker and its ring hold nine"
        );
        assert_eq!(
            after_failures,
            (0, 0, 0),
            "a refused group leaves nothing behind"
        );
        assert_eq!(open_group, Ok(()));
        assert_eq!(
            sim.groups
                .get(GroupId(0))
                .map(|group| group.members.clone()),
            Some(vec![MemberId(0), MemberId(1)]),
            "the refusals took no target numbers"
        );
    }

    #[test]
    fn a_group_stands_its_first_member_on_the_marker_then_the_axis_points_then_the_diagonals() {
        let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

        let spawned = sim.spawn_group(0, &[Grade::Experienced; 9]);

        assert_eq!(spawned, Ok(()));
        let offsets: Vec<Vec2> = (0..9)
            .map(|member| {
                let at = position_of(&sim, member);
                assert!((at.y - STAND_HEIGHT).abs() < 1e-3, "{at:?}");
                Vec2::new(at.x - GROUP_MARKER.x, at.z - GROUP_MARKER.z)
            })
            .collect();
        assert!(offsets[0].length() < 1e-3, "{:?}", offsets[0]);
        let mut axes: Vec<(i32, i32)> = offsets[1..5]
            .iter()
            .map(|offset| {
                assert!((offset.length() - 1.2).abs() < 1e-3, "{offset:?}");
                (
                    (offset.x / 1.2).round() as i32,
                    (offset.y / 1.2).round() as i32,
                )
            })
            .collect();
        axes.sort_unstable();
        assert_eq!(
            axes,
            [(-1, 0), (0, -1), (0, 1), (1, 0)],
            "the four axis points first"
        );
        let mut diagonals: Vec<(i32, i32)> = offsets[5..9]
            .iter()
            .map(|offset| {
                assert!((offset.length() - 1.2).abs() < 1e-3, "{offset:?}");
                assert!((offset.x.abs() - offset.y.abs()).abs() < 1e-3, "{offset:?}");
                (offset.x.signum() as i32, offset.y.signum() as i32)
            })
            .collect();
        diagonals.sort_unstable();
        assert_eq!(diagonals, [(-1, -1), (-1, 1), (1, -1), (1, 1)]);
        for a in 0..9 {
            for b in a + 1..9 {
                let apart = offsets[a].distance(offsets[b]);
                assert!(apart >= 0.81, "members {a} and {b} stand {apart} m apart");
            }
        }
        assert_eq!(
            sim.groups
                .get(GroupId(0))
                .map(|group| group.members.clone()),
            Some((0..9).map(MemberId).collect())
        );
    }

    #[test]
    fn formation_points_within_two_hull_radii_of_a_living_character_are_skipped() {
        let ring = 1.2;
        let markers = [
            GROUP_MARKER,
            GROUP_MARKER + Vec3::new(ring, 0.0, 0.0),
            GROUP_MARKER + Vec3::new(-ring, 0.0, 0.0),
            GROUP_MARKER + Vec3::new(0.0, 0.0, ring),
        ];
        let crowded = || {
            let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
            let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
            for marker in 1..4 {
                sim.spawn_enemy(marker, Grade::Experienced)
                    .expect("the marker is free");
            }
            sim
        };
        let mut sim = crowded();
        let mut full = crowded();
        let mut too_many = crowded();

        let spawned = sim.spawn_group(0, &[Grade::Experienced; 2]);
        // The marker, the one axis point left and the four diagonals are clear: six places.
        let six = full.spawn_group(0, &[Grade::Experienced; 6]);
        let seven = too_many.spawn_group(0, &[Grade::Experienced; 7]);

        assert_eq!(spawned, Ok(()));
        let member = position_of(&sim, 4);
        assert!(
            flat(member, GROUP_MARKER + Vec3::new(0.0, 0.0, -ring)) < 1e-3,
            "the only axis point left is south of the marker: {member:?}"
        );
        assert_eq!(six, Ok(()), "six places are clear");
        assert_eq!(
            seven,
            Err(SpawnError::NoRoomForGroup { marker: 0 }),
            "a seventh has nowhere to stand"
        );
        assert_eq!(too_many.enemy_count(), 3, "the refusal spawned nobody");
    }

    #[test]
    fn spawn_enemy_still_adds_a_group_of_one() {
        let mut arena = (*arena_with(
            &[],
            Vec3::ZERO,
            &[GROUP_MARKER, Vec3::new(5.0, 0.0, 10.0)],
            &[BEHIND_GROUP],
        ))
        .clone();
        arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0)];
        let mut sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);

        sim.spawn_enemy(0, Grade::Experienced).expect("free");
        sim.spawn_enemy(1, Grade::Veteran).expect("free");

        assert_eq!(sim.groups.len(), 2);
        let members: Vec<Vec<MemberId>> = (0..2)
            .map(|group| {
                sim.groups
                    .get(GroupId(group))
                    .expect("a group per enemy")
                    .members
                    .clone()
            })
            .collect();
        assert_eq!(
            members,
            [vec![MemberId(1)], vec![MemberId(2)]],
            "target numbers, after the dummy"
        );
    }

    #[test]
    fn enemies_that_start_on_the_markers_are_a_group_of_one_each() {
        let markers = [
            GROUP_MARKER,
            Vec3::new(5.0, 0.0, 10.0),
            Vec3::new(-5.0, 0.0, 10.0),
        ];
        let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);

        let sim = SearchlightSim::start(arena, config());

        assert_eq!(sim.groups.len(), 3);
        for group in 0..3 {
            assert_eq!(
                sim.groups
                    .get(GroupId(group))
                    .map(|group| group.members.clone()),
                Some(vec![MemberId(u16::try_from(group).expect("a few groups"))])
            );
        }
    }

    #[test]
    fn a_killed_member_leaves_its_group_and_the_group_keeps_its_place() {
        let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
        let mut sim = sim_with_groups(arena, config(), &[(0, &EXPERIENCED)]);

        sim.kill_enemy(1);
        sim.tick(&god(), DT);
        let after_one = sim
            .groups
            .get(GroupId(0))
            .map(|group| group.members.clone());
        sim.kill_enemy(0);
        sim.kill_enemy(2);
        sim.tick(&god(), DT);

        assert_eq!(after_one, Some(vec![MemberId(0), MemberId(2)]));
        assert_eq!(sim.groups.len(), 1, "the emptied group stays where it is");
        assert_eq!(
            sim.groups
                .get(GroupId(0))
                .map(|group| group.members.is_empty()),
            Some(true)
        );
    }

    #[test]
    fn a_restart_rebuilds_groups_and_the_group_stream() {
        let fresh_group = SimRng::new(7, StreamId::named("searchlight.group_tactics"));
        let mut sim = near_sim(&EXPERIENCED);
        play(&mut sim, &aimed_away(false), &idle(), 10);
        let drew = sim.group_rng != fresh_group;
        let before = sim.groups.len();
        sim.kill_player();
        sim.tick(&idle(), DT);

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert!(drew, "the shot woke the group by draws");
        assert_eq!(before, 1);
        assert_eq!(sim.groups.len(), 0, "an empty start restarts with no group");
        assert_eq!(sim.group_rng, fresh_group, "the stream starts over");
        assert_eq!(sim.spawn_group(0, &EXPERIENCED), Ok(()));
        assert_eq!(
            sim.groups
                .get(GroupId(0))
                .map(|group| group.members.clone()),
            Some(vec![MemberId(0), MemberId(1), MemberId(2)]),
            "target numbers start over too"
        );
    }

    #[test]
    fn a_restart_of_an_at_markers_sim_rebuilds_a_group_of_one_per_marker() {
        let markers = [GROUP_MARKER, Vec3::new(5.0, 0.0, 10.0)];
        let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
        let mut sim = SearchlightSim::start(arena, config());
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        sim.kill_player();
        sim.tick(&idle(), DT);

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(sim.groups.len(), 2);
        for group in 0..2 {
            assert_eq!(
                sim.groups
                    .get(GroupId(group))
                    .map(|group| group.members.len()),
                Some(1)
            );
        }
    }

    #[test]
    fn a_group_wakes_toward_the_second_shot_after_a_first_one_out_of_earshot() {
        let first_spot = Vec3::new(0.0, 0.0, -20.0);
        let mut config = config();
        config.enemy.sight_range = 5.0;
        // The group stands where it is, so the walk up to it is the only change in range.
        config.enemy.patrol_speed = 0.0;
        let arena = arena_with(&[], first_spot, &[GROUP_MARKER], &[BEHIND_GROUP]);
        let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED)]);
        let mut left_patrol_early = false;

        for tick in 0..60 {
            let command = if tick == 0 { aimed_away(true) } else { idle() };
            sim.tick(&command, DT);
            left_patrol_early |= (0..3).any(|member| !is_patrolling(brain_of(&sim, member)));
        }
        let mut walked = 0;
        while flat(sim.player().position, GROUP_MARKER) > 14.0 && walked < 2000 {
            let turn_round = if walked == 0 { PI } else { 0.0 };
            sim.tick(
                &SearchlightCommand {
                    movement: CharacterCommand {
                        forward: 1.0,
                        yaw_delta: turn_round,
                        ..CharacterCommand::default()
                    },
                    ..SearchlightCommand::default()
                },
                DT,
            );
            walked += 1;
        }
        play(&mut sim, &idle(), &idle(), 30);
        let second_spot = sim.player().position;
        let asleep_before_the_second = (0..3).all(|member| is_patrolling(brain_of(&sim, member)));
        play(&mut sim, &aimed_away(true), &idle(), 90);

        assert!(!left_patrol_early, "a shot 30 m away woke the group");
        assert!(flat(second_spot, GROUP_MARKER) <= 15.0, "{second_spot:?}");
        assert!(asleep_before_the_second, "walking up woke the group");
        for member in 0..3 {
            let brain = brain_of(&sim, member);
            assert!(
                matches!(
                    brain,
                    Brain::Chase { last_seen, .. }
                        if flat(last_seen, second_spot) < 1.0 && flat(last_seen, first_spot) > 10.0
                ),
                "member {member} should chase the second shot at {second_spot:?}: {brain:?}"
            );
        }
    }

    #[test]
    fn two_sleeping_groups_in_earshot_of_one_shot_both_wake_on_the_same_ticks_every_run() {
        let wake_ticks = || {
            let mut config = config();
            config.enemy.sight_range = 5.0;
            let markers = [
                GROUP_MARKER + Vec3::new(-4.0, 0.0, 0.0),
                GROUP_MARKER + Vec3::new(4.0, 0.0, 0.0),
            ];
            let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
            let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)]);
            let mut woke: [Option<usize>; 6] = [None; 6];
            for tick in 0..120 {
                let command = if tick == 0 { aimed_away(true) } else { idle() };
                sim.tick(&command, DT);
                for (member, at) in woke.iter_mut().enumerate() {
                    if at.is_none() && !is_patrolling(brain_of(&sim, member)) {
                        *at = Some(tick);
                    }
                }
            }
            woke
        };

        let first = wake_ticks();
        let second = wake_ticks();

        assert!(
            first.iter().all(Option::is_some),
            "every member of both groups wakes: {first:?}"
        );
        assert_eq!(first, second);
    }

    #[test]
    fn a_group_still_stands_with_the_player_blocking_one_of_its_formation_points() {
        let player = GROUP_MARKER + Vec3::new(1.3, 0.0, 0.0);
        let arena = arena_with(&[], player, &[GROUP_MARKER], &[BEHIND_GROUP]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

        let spawned = sim.spawn_group(0, &[Grade::Experienced; 3]);

        assert_eq!(spawned, Ok(()));
        assert_eq!(sim.enemy_count(), 3);
        let clearance = 2.0 * sim.character_body().standing.hull.radius;
        for member in 0..3 {
            let apart = flat(position_of(&sim, member), player);
            assert!(
                apart >= clearance,
                "member {member} stands {apart} m from the player, closer than {clearance}"
            );
        }
    }
}

#[cfg(test)]
mod rapid_fire_tests {
    use moho_physics::CharacterCommand;

    use super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

    /// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
    const COOLDOWN_TICKS: u32 = 6;

    /// Ticks walked before a volley so the speed and the spread have settled.
    const WARM_UP: usize = 10;

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = COOLDOWN_TICKS;
        config.move_settings.max_speed = 1.0;
        config.move_settings.friction = 100.0;
        config.move_settings.ground_accel = 1000.0;
        config
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    fn command(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward,
                ..CharacterCommand::default()
            },
            fire,
            simple,
            ..SearchlightCommand::default()
        }
    }

    fn idle(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&command(forward, false, false), DT);
        }
    }

    /// One shot: the spread the crosshair showed as it left, and its direction as `(x, y)`
    /// tangents off the view direction (+Z).
    #[derive(Debug)]
    struct Shot {
        shown: f32,
        offset: (f32, f32),
    }

    /// Holds the trigger while walking at `forward` until `count` rounds leave.
    fn rapid(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<Shot> {
        let held = command(forward, true, false);
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let shown = sim.player_spread();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                shots.push(Shot {
                    shown,
                    offset: (velocity.x / velocity.z, velocity.y / velocity.z),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the volley ran out of ticks");
        shots
    }

    fn single(sim: &mut SearchlightSim) -> Shot {
        let shown = sim.player_spread();
        sim.tick(&command(0.0, true, false), DT);
        assert!(sim.drain_feedback().contains(&Feedback::Fired));
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        Shot {
            shown,
            offset: (velocity.x / velocity.z, velocity.y / velocity.z),
        }
    }

    fn settle_ticks(config: &SimConfig) -> usize {
        (config.accuracy.settle_seconds / DT).ceil() as usize + 2
    }

    #[test]
    fn the_first_rapid_shot_is_exact_and_each_later_one_wider() {
        let config = config();
        let tuning = config.accuracy;
        let mut sim = sim_with(config);

        let shots = rapid(&mut sim, 0.0, 5);

        assert_eq!(shots[0].shown, 0.0);
        assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is exact");
        assert!(
            shots[..5]
                .windows(2)
                .all(|pair| pair[0].shown < pair[1].shown),
            "the first five shots do not each widen: {shots:?}"
        );
        let one_cooldown = tuning.fire_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
        assert!(
            (shots[1].shown - (tuning.per_shot - one_cooldown)).abs() < 1e-4,
            "the second shot's spread {} is not one shot less one cooldown's fall",
            shots[1].shown
        );
        assert!(
            shots[1..].iter().all(|shot| shot.offset != (0.0, 0.0)),
            "a widened cone drew nothing: {shots:?}"
        );
    }

    #[test]
    fn shots_a_settle_time_apart_are_all_exact() {
        let config = config();
        let wait = settle_ticks(&config);
        let mut sim = sim_with(config);

        let mut shots = Vec::new();
        for _ in 0..5 {
            shots.push(single(&mut sim));
            assert!(
                sim.player_spread() > 0.0,
                "the shot opened nothing to reset"
            );
            idle(&mut sim, 0.0, wait);
        }

        assert!(
            shots
                .iter()
                .all(|shot| shot.shown == 0.0 && shot.offset == (0.0, 0.0)),
            "{shots:?}"
        );
    }

    #[test]
    fn after_a_pause_the_next_shot_is_exact() {
        let config = config();
        let wait = settle_ticks(&config);
        let mut sim = sim_with(config);
        let group = rapid(&mut sim, 0.0, 5);

        let open = sim.player_spread();
        idle(&mut sim, 0.0, wait);
        let closed = sim.player_spread();
        let next = single(&mut sim);

        assert!(
            group[4].shown > 0.0 && open > 0.0,
            "rapid fire opened nothing"
        );
        assert_eq!(closed, 0.0, "the crosshair's gap closes to today's");
        assert_eq!(next.offset, (0.0, 0.0));
    }

    #[test]
    fn moving_and_rapid_fire_add_up_and_stop_at_the_total_cap() {
        let config = config();
        let tuning = config.accuracy;
        let mut walking = sim_with(config.clone());
        idle(&mut walking, 1.0, WARM_UP);
        let mut standing = sim_with(config);

        let moving = rapid(&mut walking, 1.0, 8);
        let still = rapid(&mut standing, 0.0, 8);

        assert!(
            (moving[0].shown - tuning.walk_spread).abs() < 1e-4,
            "walking alone: {}",
            moving[0].shown
        );
        assert!(
            moving[4].shown > moving[0].shown,
            "no wider than walking alone"
        );
        assert!(
            moving[4].shown > still[4].shown,
            "no wider than rapid fire alone"
        );
        assert!(
            moving
                .iter()
                .all(|shot| shot.shown <= tuning.total_cap + 1e-6),
            "past the total cap: {moving:?}"
        );
        assert!(
            (moving[4].shown - tuning.total_cap).abs() < 1e-4,
            "the fifth shot reads {}, the cap is {}",
            moving[4].shown,
            tuning.total_cap
        );
    }

    #[test]
    fn a_round_that_leaves_opens_the_group_in_both_models_and_with_a_blocked_muzzle() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
        let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

        for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
            for (model, simple) in [("simple", true), ("flight", false)] {
                let mut config = config();
                config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                    .expect("the placeholder offset is in range");
                let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
                idle(&mut sim, 0.0, 5);

                sim.tick(&command(0.0, true, simple), DT);

                assert!(
                    sim.drain_feedback().contains(&Feedback::Fired),
                    "{muzzle} {model}: the rifle fired"
                );
                assert!(
                    sim.player_spread() > 0.0,
                    "{muzzle} {model}: the shot left the group closed"
                );
            }
        }
    }

    #[test]
    fn with_the_shipped_tuning_a_shot_exactly_the_settle_time_after_a_capped_burst_is_exact() {
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content");
        let shipped = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
            .expect("the shipped tuning loads");
        let mut config = config();
        config.accuracy = shipped.accuracy;
        config.cooldown_ticks = shipped.cooldown_ticks;
        let settle = (config.accuracy.settle_seconds * 60.0).round() as usize;
        let mut sim = sim_with(config);
        let burst = rapid(&mut sim, 0.0, 12);

        idle(&mut sim, 0.0, settle - 1);
        let after = single(&mut sim);

        assert!(burst[11].shown > 0.0, "the burst opened nothing");
        assert_eq!(settle, 21);
        assert_eq!(after.shown, 0.0, "{after:?}");
        assert_eq!(after.offset, (0.0, 0.0));
    }

    #[test]
    fn one_pull_held_through_the_cooldown_releases_one_round_and_opens_the_group_once() {
        let mut sim = sim_with(config());
        idle(&mut sim, 0.0, 5);
        sim.drain_feedback();
        let mut fired = 0;

        for _ in 0..COOLDOWN_TICKS {
            sim.tick(&command(0.0, true, false), DT);
            fired += sim
                .drain_feedback()
                .iter()
                .filter(|feedback| **feedback == Feedback::Fired)
                .count();
        }

        let tuning = sim.config().accuracy;
        assert_eq!(fired, 1);
        assert!(sim.player_spread() > 0.0);
        assert!(
            sim.player_spread() <= tuning.per_shot,
            "{} is more than one shot's {}",
            sim.player_spread(),
            tuning.per_shot
        );
    }

    #[test]
    fn a_pull_that_releases_no_round_opens_nothing() {
        let mut no_stats = config();
        no_stats.rounds.clear();
        let mut empty = test_config(rifle_from(mag(30, 0)), vec![]);
        empty.cooldown_ticks = COOLDOWN_TICKS;
        let rows = [
            ("rounds with no stats", no_stats, Feedback::Fired),
            ("an empty magazine", empty, Feedback::Dry),
        ];

        for (row, config, pulled) in rows {
            let mut sim = sim_with(config);
            idle(&mut sim, 0.0, 5);
            sim.drain_feedback();

            sim.tick(&command(0.0, true, false), DT);

            assert!(sim.drain_feedback().contains(&pulled), "{row}");
            assert_eq!(sim.player_spread(), 0.0, "{row}: nothing left the rifle");
        }
    }
}

#[cfg(test)]
mod kick_tests {
    use moho_physics::{CharacterCommand, PITCH_LIMIT};

    use super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

    /// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
    const COOLDOWN_TICKS: u32 = 6;

    /// Close enough for angles that went through a sine, a tangent and a division.
    const CLOSE: f32 = 1e-5;

    /// Spread is off, so a shot leaves exactly along the (kicked) view and a test can compare it
    /// to the view's direction.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = COOLDOWN_TICKS;
        config.accuracy.per_shot = 0.0;
        config
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    fn command(fire: bool, pitch_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta,
                ..CharacterCommand::default()
            },
            fire,
            ..SearchlightCommand::default()
        }
    }

    fn idle(sim: &mut SearchlightSim, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&command(false, 0.0), DT);
        }
    }

    fn settle_ticks(config: &SimConfig) -> usize {
        (config.accuracy.settle_seconds / DT).ceil() as usize + 2
    }

    /// One shot: the kick the view carried as the tick began, and the round's direction as
    /// `(x, y)` tangents off +Z.
    #[derive(Debug)]
    struct Fired {
        kick_before: f32,
        offset: (f32, f32),
    }

    fn offset_of(sim: &SearchlightSim) -> (f32, f32) {
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        (velocity.x / velocity.z, velocity.y / velocity.z)
    }

    /// Holds the trigger until `count` rounds have left.
    fn rapid(sim: &mut SearchlightSim, count: usize) -> Vec<Fired> {
        let held = command(true, 0.0);
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                shots.push(Fired {
                    kick_before,
                    offset: offset_of(sim),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the burst ran out of ticks");
        shots
    }

    fn single(sim: &mut SearchlightSim) -> Fired {
        rapid(sim, 1).remove(0)
    }

    /// A tick that turns the view by `pitch_delta` without a pull, then the pitch it left.
    fn turn(sim: &mut SearchlightSim, pitch_delta: f32) -> f32 {
        sim.tick(&command(false, pitch_delta), DT);
        sim.player().pitch
    }

    fn assert_close(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < CLOSE,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_shot_kicks_the_view_up_and_it_falls_back_to_nothing() {
        let config = config();
        let tuning = config.accuracy;
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        assert_eq!(sim.player_kick(), 0.0, "a settled player is not kicked");

        sim.tick(&command(true, 0.0), DT);

        assert!(sim.drain_feedback().contains(&Feedback::Fired));
        let fall = tuning.kick_cap / tuning.settle_seconds * DT;
        assert_close(
            sim.player_kick(),
            tuning.kick_per_shot - fall,
            "one shot's kick less the tick's fall",
        );
        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0, "settled after the settle time");
    }

    #[test]
    fn the_second_rapid_shot_leaves_along_the_kicked_view() {
        let config = config();
        let tuning = config.accuracy;
        let mut sim = sim_with(config);
        idle(&mut sim, 5);

        let shots = rapid(&mut sim, 4);

        assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is unkicked");
        let cooldown_fall = tuning.kick_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
        assert_close(
            shots[1].kick_before,
            tuning.kick_per_shot - cooldown_fall,
            "the kick the second shot meets",
        );
        for (index, shot) in shots.iter().enumerate().skip(1) {
            assert!(shot.kick_before > 0.0, "shot {index} meets no kick");
            assert_close(
                shot.offset.1,
                shot.kick_before.tan(),
                &format!("shot {index} climb"),
            );
            assert!(
                shot.offset.0.abs() < CLOSE,
                "shot {index} drifted sideways: {:?}",
                shot.offset
            );
        }
        assert!(
            shots
                .windows(2)
                .all(|pair| pair[0].kick_before < pair[1].kick_before),
            "a burst at the shipped cooldown climbs: {shots:?}"
        );
    }

    #[test]
    fn the_kick_adds_to_the_players_own_pitch_and_never_writes_it() {
        let mut sim = sim_with(config());
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.2);

        let shots = rapid(&mut sim, 3);

        for (index, shot) in shots.iter().enumerate() {
            assert_close(
                shot.offset.1,
                (aimed + shot.kick_before).tan(),
                &format!("shot {index}"),
            );
        }
        assert!(shots[2].kick_before > 0.0, "the burst kicked nothing");
        assert_eq!(
            sim.player().pitch,
            aimed,
            "the kick is not in the player's pitch"
        );
    }

    #[test]
    fn after_settling_the_shot_view_is_the_pre_burst_view() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.3);
        let before = single(&mut sim);
        idle(&mut sim, settle);
        let burst = rapid(&mut sim, 3);

        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0, "no kick left after the settle time");
        let after = single(&mut sim);

        assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
        assert_close(before.offset.1, aimed.tan(), "the pre-burst shot");
        assert_eq!(after.kick_before, 0.0, "the view settled");
        assert_close(after.offset.1, aimed.tan(), "the settled shot");
    }

    #[test]
    fn aim_moved_down_during_a_burst_is_kept_after_the_kick_settles() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.2);
        let first = single(&mut sim);
        let lowered = turn(&mut sim, -0.1);
        let burst = rapid(&mut sim, 2);

        idle(&mut sim, settle);
        let after = single(&mut sim);

        assert!(burst[1].kick_before > 0.0, "the burst kicked nothing");
        assert_close(
            lowered,
            aimed - 0.1,
            "the player's pitch fell by the amount",
        );
        assert_close(first.offset.1, aimed.tan(), "the shot before moving down");
        assert_eq!(after.kick_before, 0.0, "the view settled");
        assert_close(
            after.offset.1,
            (aimed - 0.1).tan(),
            "the view is the amount below where it aimed",
        );
        assert_eq!(sim.player().pitch, lowered);
    }

    #[test]
    fn the_players_body_aims_at_the_unkicked_pitch_through_a_burst() {
        let model = Arc::new(
            moho_level::load_model(&crate::assets_root().join(crate::body::PLAYER_BODY))
                .expect("the placeholder player body loads"),
        );
        let gaits = crate::test_support::measured_gaits(&model);
        let mut sim = sim_with(config()).with_player_body(model, gaits);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.3);
        let held = command(true, 0.0);
        let mut highest_kick = 0.0_f32;

        for tick in 0..40 {
            sim.tick(&held, DT);

            highest_kick = highest_kick.max(sim.player_kick());
            let aim = sim
                .player_animator()
                .expect("the sim has a player body")
                .aim_pitch();
            assert_close(aim, aimed, &format!("tick {tick}: the body's aim"));
        }

        assert!(highest_kick > 0.0, "the burst kicked nothing");
    }

    #[test]
    fn kick_at_the_pitch_limit_is_clamped() {
        let mut sim = sim_with(config());
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 3.0);
        assert_eq!(aimed, PITCH_LIMIT, "the player looks straight up");

        let held = command(true, 0.0);
        let mut climbed = 0;
        for _ in 0..40 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                assert_close(
                    velocity.normalize().y,
                    PITCH_LIMIT.sin(),
                    "the shot stays at the limit",
                );
                if kick_before > 0.0 {
                    climbed += 1;
                }
            }
        }

        assert!(climbed >= 2, "only {climbed} shots met a kick");
        assert_eq!(sim.player().pitch, PITCH_LIMIT);
    }

    #[test]
    fn aiming_down_at_the_limit_while_the_kick_settles_never_passes_the_limit() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let at_limit = turn(&mut sim, 3.0);
        assert_eq!(at_limit, PITCH_LIMIT);
        let burst = rapid(&mut sim, 3);
        assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
        let lowered = turn(&mut sim, -0.01);
        let held = command(true, 0.0);
        let mut clamped = 0;

        for _ in 0..40 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                let wanted = (lowered + kick_before).min(PITCH_LIMIT);
                assert_close(velocity.normalize().y, wanted.sin(), "the shot's climb");
                assert!(velocity.normalize().y <= PITCH_LIMIT.sin() + CLOSE);
                clamped += usize::from(lowered + kick_before > PITCH_LIMIT);
            }
        }

        assert!(clamped >= 1, "no shot was held down by the limit");
        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0);
        let after = single(&mut sim);
        assert_close(after.offset.1, lowered.tan(), "the settled shot");
        assert_eq!(sim.player().pitch, lowered);
    }

    #[test]
    fn one_capped_burst_of_the_shipped_tuning_is_exactly_settled_after_the_settle_ticks() {
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content");
        let shipped = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
            .expect("the shipped tuning loads");
        let mut config = config();
        config.accuracy = shipped.accuracy;
        config.cooldown_ticks = shipped.cooldown_ticks;
        let ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let burst = rapid(&mut sim, 12);
        assert!(burst[11].kick_before > 0.0, "the burst kicked nothing");

        idle(&mut sim, ticks);

        assert_eq!(sim.player_kick(), 0.0, "residue after {ticks} ticks");
    }

    fn leaning(fire: bool, pitch_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..command(fire, pitch_delta)
        }
    }

    /// A sim leaned fully right with the muzzle off the eye's axis, so the roll and the shift
    /// show in where a round starts.
    fn leaned_sim(kick_per_shot: f32) -> SearchlightSim {
        let mut config = config();
        config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
            .expect("the placeholder offset is in range");
        config.accuracy.kick_per_shot = kick_per_shot;
        config.lean.blend_seconds = 0.1;
        let mut sim = sim_with(config);
        for _ in 0..40 {
            sim.tick(&leaning(false, 0.0), DT);
        }
        assert!(sim.player_lean().amount() > 0.99, "the lean never settled");
        sim
    }

    #[test]
    fn a_kicked_shot_while_leaning_is_the_leaned_shot_of_a_view_raised_by_the_kick() {
        let mut kicked = leaned_sim(0.02);
        let mut plain = leaned_sim(0.0);
        let held = leaning(true, 0.0);
        let mut second = None;
        let mut fired = 0;
        for _ in 0..40 {
            let kick_before = kicked.player_kick();
            kicked.tick(&held, DT);
            if kicked.drain_feedback().contains(&Feedback::Fired) {
                fired += 1;
                if fired == 2 {
                    second = Some((kick_before, kicked.rounds_in_flight().last().cloned()));
                    break;
                }
            }
        }
        let (kick_before, round) = second.expect("a second shot left");
        let round = round.expect("the second round is in the air");
        assert!(kick_before > 0.0, "the second shot met no kick");

        plain.tick(&leaning(false, kick_before), DT);
        plain.tick(&held, DT);

        assert!(plain.drain_feedback().contains(&Feedback::Fired));
        let reference = plain
            .rounds_in_flight()
            .last()
            .expect("the reference round is in the air");
        assert!(
            round.flight.position.distance(reference.flight.position) < 1e-5,
            "the kicked round starts at {:?}, the raised view's at {:?}",
            round.flight.position,
            reference.flight.position
        );
        assert!(
            round.flight.velocity.distance(reference.flight.velocity) < 1e-2,
            "the kicked round flies {:?}, the raised view's {:?}",
            round.flight.velocity,
            reference.flight.velocity
        );
    }

    #[test]
    fn the_kick_settles_on_the_same_schedule_standing_or_walking() {
        let mut standing = sim_with(config());
        let mut walking = sim_with(config());
        let walk = SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let walk_and_fire = SearchlightCommand { fire: true, ..walk };
        idle(&mut standing, 10);
        for _ in 0..10 {
            walking.tick(&walk, DT);
        }

        standing.tick(&command(true, 0.0), DT);
        walking.tick(&walk_and_fire, DT);

        assert!(walking.player_spread() > 0.0, "the walker has spread");
        for tick in 0..30 {
            assert_eq!(
                standing.player_kick().to_bits(),
                walking.player_kick().to_bits(),
                "tick {tick}: the kick"
            );
            standing.tick(&command(false, 0.0), DT);
            walking.tick(&walk, DT);
        }
        assert_eq!(walking.player_kick(), 0.0);
    }

    #[test]
    fn rapid_fire_replays_match_view_and_rounds() {
        let script = |tick: usize| {
            let pitch_delta = match tick {
                8 => 0.1,
                31 => -0.05,
                _ => 0.0,
            };
            command(tick >= 5, pitch_delta)
        };
        let mut first = sim_with(config());
        let mut second = sim_with(config());
        let mut fired = 0;
        let mut kicked = 0;

        for tick in 0..90 {
            first.tick(&script(tick), DT);
            second.tick(&script(tick), DT);

            assert_eq!(first.player(), second.player(), "tick {tick}: the view");
            assert_eq!(
                first.player_kick().to_bits(),
                second.player_kick().to_bits(),
                "tick {tick}: the kick"
            );
            let velocities = |sim: &SearchlightSim| -> Vec<Vec3> {
                sim.rounds_in_flight()
                    .iter()
                    .map(|round| round.flight.velocity)
                    .collect()
            };
            assert_eq!(
                velocities(&first),
                velocities(&second),
                "tick {tick}: rounds"
            );
            let feedback = first.drain_feedback();
            assert_eq!(feedback, second.drain_feedback(), "tick {tick}: feedback");
            fired += feedback.iter().filter(|f| **f == Feedback::Fired).count();
            kicked += usize::from(first.player_kick() > 0.0);
        }

        assert!(fired >= 10, "only {fired} rounds fired");
        assert!(kicked > 60, "the view was kicked on only {kicked} ticks");
    }

    #[test]
    fn a_pull_that_releases_no_round_kicks_nothing() {
        let mut no_stats = config();
        no_stats.rounds.clear();
        let mut empty = test_config(rifle_from(mag(30, 0)), vec![]);
        empty.cooldown_ticks = COOLDOWN_TICKS;
        let rows = [
            ("rounds with no stats", no_stats, Feedback::Fired),
            ("an empty magazine", empty, Feedback::Dry),
        ];

        for (row, config, pulled) in rows {
            let mut sim = sim_with(config);
            idle(&mut sim, 5);
            sim.drain_feedback();

            sim.tick(&command(true, 0.0), DT);

            assert!(sim.drain_feedback().contains(&pulled), "{row}");
            assert_eq!(sim.player_kick(), 0.0, "{row}: nothing left the rifle");
        }
    }

    #[test]
    fn a_round_that_leaves_kicks_the_view_in_both_models_and_with_a_blocked_muzzle() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
        let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

        for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
            for (model, simple) in [("simple", true), ("flight", false)] {
                let mut config = config();
                config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                    .expect("the placeholder offset is in range");
                let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
                idle(&mut sim, 5);
                let pull = SearchlightCommand {
                    simple,
                    ..command(true, 0.0)
                };

                sim.tick(&pull, DT);

                assert!(
                    sim.drain_feedback().contains(&Feedback::Fired),
                    "{muzzle} {model}: the rifle fired"
                );
                assert!(
                    sim.player_kick() > 0.0,
                    "{muzzle} {model}: the shot left the view unkicked"
                );
            }
        }
    }
}

#[cfg(test)]
mod muzzle_tests {
    use moho_physics::CharacterCommand;

    use super::*;
    use crate::test_support::{
        DT, arena_with_controls, long_floor, mag, rifle_from, run_until_settled, test_config,
        world_with,
    };

    const FLOOR: (Vec3, Vec3) = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        // These tests are about where the muzzle sits and the line from it; a kick would turn the
        // view between shots.
        config.accuracy.kick_per_shot = 0.0;
        config.move_settings.max_speed = 1.0;
        config.move_settings.friction = 100.0;
        config.move_settings.ground_accel = 1000.0;
        config
    }

    /// A sim with the player at the origin facing +Z, settled on the floor of `world`.
    fn settled(world: PhysicsWorld, dummies: &[Vec3], config: SimConfig) -> SearchlightSim {
        let mut sim = SearchlightSim::new(world, Vec3::ZERO, dummies, config);
        for _ in 0..5 {
            sim.tick(&SearchlightCommand::default(), DT);
        }
        sim.drain_feedback();
        sim
    }

    fn pull(simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            simple,
            ..SearchlightCommand::default()
        }
    }

    /// The configured offset in world axes for a level view facing +Z, where right is -X.
    fn level_offset(config: &SimConfig) -> Vec3 {
        let muzzle = config.muzzle;
        Vec3::new(-muzzle.side(), -muzzle.down(), muzzle.forward())
    }

    fn near(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        a.distance(b) < tolerance
    }

    fn impacts(feedback: &[Feedback]) -> Vec<Vec3> {
        feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::Impact { point, .. } => Some(*point),
                _ => None,
            })
            .collect()
    }

    fn hits(feedback: &[Feedback]) -> Vec<(u16, BodyPart)> {
        feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::Hit { target, part, .. } => Some((*target, *part)),
                _ => None,
            })
            .collect()
    }

    /// Fires `simple` or in flight and returns the feedback until the shot has landed: the firing
    /// tick alone in Simple, else every tick until no round is in the air.
    fn shoot(sim: &mut SearchlightSim, simple: bool) -> Vec<Feedback> {
        if simple {
            sim.tick(&pull(true), DT);
            sim.drain_feedback()
        } else {
            run_until_settled(sim, &pull(false))
        }
    }

    #[test]
    fn a_fired_round_starts_right_of_below_and_ahead_of_the_eye() {
        let config = config();
        let offset = config.muzzle;
        let mut sim = settled(long_floor(), &[], config);
        let eye = sim.player_eye();

        sim.tick(&pull(false), DT);

        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        let from = trace.from - eye;
        assert!(
            (-from.x - offset.side()).abs() < 1e-4,
            "right of the eye (-X facing +Z) by {}, got {from:?}",
            offset.side()
        );
        assert!(
            (-from.y - offset.down()).abs() < 1e-4,
            "below the eye by {}, got {from:?}",
            offset.down()
        );
        assert!(
            (from.z - offset.forward()).abs() < 1e-4,
            "ahead of the eye by {}, got {from:?}",
            offset.forward()
        );
        let in_flight = sim.rounds_in_flight();
        assert_eq!(in_flight.len(), 1);
        assert!(near(in_flight[0].flight.position, trace.from, 1e-4));
    }

    #[test]
    fn a_settled_simple_shot_strikes_the_crosshair_point_at_each_distance() {
        for distance in [5.0, 20.0, 50.0] {
            let wall = (
                Vec3::new(-10.0, 0.0, distance),
                Vec3::new(10.0, 4.0, distance + 0.5),
            );
            let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
            let eye = sim.player_eye();

            let feedback = shoot(&mut sim, true);

            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{distance} m: {feedback:?}");
            let crosshair_point = Vec3::new(eye.x, eye.y, distance);
            assert!(
                near(struck[0], crosshair_point, 0.01),
                "{distance} m: struck {:?}, the crosshair is on {crosshair_point:?}",
                struck[0]
            );
        }
    }

    #[test]
    fn a_settled_flying_round_lands_on_the_crosshair_point_less_its_drop() {
        let distance = 20.0;
        let wall = (
            Vec3::new(-10.0, 0.0, distance),
            Vec3::new(10.0, 4.0, distance + 0.5),
        );
        let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
        let eye = sim.player_eye();

        let feedback = shoot(&mut sim, false);

        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{feedback:?}");
        // The test round leaves at 940 m/s and the 1/s drag sheds under 5% over 20 m, so it
        // never travels slower than this on the way; the longest flight gives the largest drop.
        let slowest_speed = 900.0_f32;
        let drop = 0.5 * 18.0 * (distance / slowest_speed).powi(2);
        assert!(
            (struck[0].x - eye.x).abs() < 0.01,
            "off the crosshair sideways: {:?}",
            struck[0]
        );
        assert!(
            struck[0].y <= eye.y + 0.01 && struck[0].y >= eye.y - drop - 0.01,
            "struck at height {}, the crosshair is at {} with {drop} m of drop",
            struck[0].y,
            eye.y
        );
        assert!((struck[0].z - distance).abs() < 0.01, "{:?}", struck[0]);
    }

    #[test]
    fn a_shot_aimed_at_a_dummys_head_hits_its_head_in_both_modes() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let mut sim = settled(world_with(&[FLOOR]), &[Vec3::new(0.0, 0.0, 20.0)], config());

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [(0, BodyPart::Head)], "{mode}");
        }
    }

    #[test]
    fn a_muzzle_inside_a_wall_lip_the_eye_clears_strikes_the_lip_at_once() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let lip = (Vec3::new(-5.0, 0.0, 0.5), Vec3::new(5.0, 1.5, 1.5));
            let dummy = Vec3::new(0.0, 0.0, 10.0);
            let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
            let eye = sim.player_eye();
            let health = sim.dummy_body(0).expect("a dummy stands").health();
            assert!(eye.y > 1.5, "the eye clears the lip: {eye:?}");

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            let along = (0.5 - eye.z) / offset.z;
            let on_the_lip = eye + offset * along;
            assert!(
                near(struck[0], on_the_lip, 0.01),
                "{mode}: struck {:?}, the eye-to-muzzle line meets the lip at {on_the_lip:?}",
                struck[0]
            );
            if simple {
                assert!(sim.rounds_in_flight().is_empty(), "{mode}");
            }
        }
    }

    #[test]
    fn a_muzzle_past_a_wall_the_player_hugs_strikes_the_wall_at_once() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));
            let dummy = Vec3::new(0.0, 0.0, 3.0);
            let mut sim = settled(world_with(&[FLOOR, wall]), &[dummy], config);
            let eye = sim.player_eye();
            let health = sim.dummy_body(0).expect("a dummy stands").health();
            assert!(offset.z > 0.53, "the muzzle is past the wall");

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            let on_the_near_face = eye + offset * ((0.43 - eye.z) / offset.z);
            assert!(
                near(struck[0], on_the_near_face, 0.01),
                "{mode}: struck {:?}, the eye-to-muzzle line meets the near face at {on_the_near_face:?}",
                struck[0]
            );
            if simple {
                assert!(sim.rounds_in_flight().is_empty(), "{mode}");
            }
        }
    }

    #[test]
    fn a_lip_several_metres_out_that_the_eye_line_clears_takes_the_aimed_round() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let lip = (
                Vec3::new(-5.0, 0.0, 3.0),
                Vec3::new(5.0, config.character_body.standing.eye_height - 0.1, 4.0),
            );
            let dummy = Vec3::new(0.0, 0.0, 10.0);
            let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
            let eye = sim.player_eye();
            assert!(eye.y > lip.1.y, "the eye line clears the lip: {eye:?}");
            let health = sim.dummy_body(0).expect("a dummy stands").health();

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            // The crosshair is on the dummy's head, whose front face is 0.12 m short of 10 m.
            let muzzle = eye + offset;
            let aim = Vec3::new(eye.x, eye.y, 10.0 - 0.12);
            let on_the_lip = muzzle + (aim - muzzle) * ((3.0 - muzzle.z) / (aim.z - muzzle.z));
            assert!(
                near(struck[0], on_the_lip, 0.02),
                "{mode}: struck {:?}, the muzzle-to-aim line meets the lip at {on_the_lip:?}",
                struck[0]
            );
        }
    }

    #[test]
    fn a_turned_and_pitched_view_places_the_muzzle_in_its_own_basis() {
        let config = config();
        let offset = config.muzzle;
        let mut sim = settled(long_floor(), &[], config);
        let (yaw, pitch) = (std::f32::consts::FRAC_PI_2, 0.3_f32);
        sim.tick(
            &SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: yaw,
                    pitch_delta: pitch,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            },
            DT,
        );
        sim.drain_feedback();
        let state = sim.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        let eye = sim.player_eye();
        assert!(
            forward.x > 0.9 && forward.y > 0.25,
            "the view turned to +X and looks up: {forward:?}"
        );

        sim.tick(&pull(false), DT);

        // Hand-computed: at yaw 90 degrees the view faces +X, so right (forward x Y) is +Z; the
        // pitch tips forward up and the view's up back toward -X.
        let (sin, cos) = (pitch.sin(), pitch.cos());
        let forward = Vec3::new(cos, sin, 0.0);
        let right = Vec3::new(0.0, 0.0, 1.0);
        let up = Vec3::new(-sin, cos, 0.0);
        let expected =
            eye + right * offset.side() - up * offset.down() + forward * offset.forward();
        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        assert!(
            near(trace.from, expected, 1e-4),
            "left from {:?}, expected {expected:?}",
            trace.from
        );
    }

    #[test]
    fn a_near_miss_is_counted_along_the_muzzle_line_not_the_eye_line() {
        let mut config = config();
        config.enemy.near_miss_radius = 1.5;
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        // Nothing is under the crosshair, so the shot runs from the muzzle toward the point 100 m
        // out. At the enemy's 12 m the eye line passes 1.53 m from its centre (outside the
        // 1.5 m radius) and the muzzle line 1.34 m from it (inside).
        let enemy = Vec3::new(-1.35, 0.0, 12.0);
        let arena = crate::test_support::arena_with(&[], Vec3::ZERO, &[enemy], &[enemy]);
        let mut sim = SearchlightSim::start(arena, config);
        for _ in 0..5 {
            sim.tick(&SearchlightCommand::default(), DT);
        }
        sim.drain_feedback();

        sim.tick(&pull(true), DT);

        let target = &sim.targets[sim.dummy_count];
        assert!(
            target.near_misses > 0 || target.under_fire.is_some(),
            "the shot from the muzzle passed the enemy within its radius and was not counted"
        );
    }

    #[test]
    fn with_nothing_under_the_crosshair_the_round_flies_through_the_convergence_point() {
        let config = config();
        let offset = level_offset(&config);
        let mut sim = settled(long_floor(), &[], config);
        let eye = sim.player_eye();

        sim.tick(&pull(false), DT);

        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        let muzzle = eye + offset;
        let convergence_point = eye + Vec3::Z * 100.0;
        let heading = trace.heading.normalize();
        let to_point = convergence_point - muzzle;
        assert!(to_point.dot(heading) > 0.0, "{heading:?}");
        let miss = to_point.cross(heading).length();
        assert!(
            miss < 1e-3,
            "the heading {heading:?} from {muzzle:?} passes {miss} m from {convergence_point:?}"
        );
    }

    #[test]
    fn a_leaned_muzzle_turns_with_the_view_roll() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let config = config();
            let tuning = config.lean;
            let offset = level_offset(&config);
            let mut sim = settled(long_floor(), &[], config);
            let leaning = SearchlightCommand {
                lean: Some(side),
                ..SearchlightCommand::default()
            };
            for _ in 0..40 {
                sim.tick(&leaning, DT);
            }
            sim.drain_feedback();

            sim.tick(
                &SearchlightCommand {
                    fire: true,
                    ..leaning
                },
                DT,
            );

            let lean = sim.player_lean();
            assert_eq!(lean.amount().abs(), 1.0, "{side:?}: a full lean");
            let &[trace] = sim.round_traces() else {
                panic!("expected one trace: {:?}", sim.round_traces());
            };
            let rolled = Quat::from_axis_angle(Vec3::Z, lean.roll(&tuning)) * offset;
            let expected = sim.player_eye() + rolled;
            assert!(
                near(trace.from, expected, 1e-4),
                "{side:?}: left from {:?}, expected {expected:?}",
                trace.from
            );
        }
    }

    /// A sim whose eye is level with the centre of dummy 0's torso, the player at the origin
    /// facing +Z and the dummy standing on `z`, with a wall 3 m out behind it.
    fn torso_level_sim_with_dummy_at(z: f32) -> SearchlightSim {
        let mut config = config();
        crate::test_support::set_eye_above_centre(&mut config, 0.25);
        let behind = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.5));
        settled(
            world_with(&[FLOOR, behind]),
            &[Vec3::new(0.0, 0.0, z)],
            config,
        )
    }

    #[test]
    fn a_muzzle_inside_a_body_at_point_blank_hits_that_body_once_and_nothing_behind_it() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            // The torso's front face is 0.12 m short of the dummy's centre: 0.6 m from the eye.
            let mut sim = torso_level_sim_with_dummy_at(0.72);

            let feedback = shoot(&mut sim, simple);

            assert_eq!(
                hits(&feedback),
                [(0, BodyPart::Torso)],
                "{mode}: {feedback:?}"
            );
            assert_eq!(impacts(&feedback), [], "{mode}");
        }
    }

    #[test]
    fn a_body_nearer_than_the_floor_but_beyond_the_muzzle_is_hit() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            // The torso's front face is 0.95 m out: past the muzzle (0.87 m), short of the 1 m
            // floor, so the aim point is clamped to 1 m, inside the body.
            let mut sim = torso_level_sim_with_dummy_at(1.07);

            let feedback = shoot(&mut sim, simple);

            assert_eq!(
                hits(&feedback),
                [(0, BodyPart::Torso)],
                "{mode}: {feedback:?}"
            );
            assert_eq!(impacts(&feedback), [], "{mode}");
        }
    }

    /// Fires from a view pitched by `pitch_delta` (clamped by the sim) standing in the open and
    /// returns the first trace of the round when it flies, with all feedback until it landed.
    fn fire_pitched(pitch_delta: f32, simple: bool) -> (Option<RoundTrace>, Vec<Feedback>) {
        let mut sim = settled(world_with(&[FLOOR]), &[], config());
        let look = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&look, DT);
        sim.drain_feedback();
        sim.tick(&pull(simple), DT);
        let first = sim.round_traces().first().copied();
        let mut feedback = sim.drain_feedback();
        for _ in 0..600 {
            if sim.rounds_in_flight().is_empty() {
                break;
            }
            sim.tick(&SearchlightCommand::default(), DT);
            feedback.extend(sim.drain_feedback());
        }
        (first, feedback)
    }

    #[test]
    fn looking_straight_down_the_round_strikes_the_floor_not_the_player() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let (first, feedback) = fire_pitched(-10.0, simple);

            if let Some(trace) = first {
                assert!(
                    trace.from.is_finite() && trace.heading.is_finite(),
                    "{mode}: {trace:?}"
                );
            } else {
                assert!(simple, "{mode}: no round flew");
            }
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            assert!(struck[0].is_finite(), "{mode}: {:?}", struck[0]);
            assert!(
                struck[0].y.abs() < 0.05,
                "{mode}: not on the floor: {:?}",
                struck[0]
            );
            assert!(
                struck[0].x.abs() < 2.0 && struck[0].z.abs() < 2.0,
                "{mode}: not below the player: {:?}",
                struck[0]
            );
            assert_eq!(hits(&feedback), [], "{mode}");
        }
    }

    #[test]
    fn looking_straight_up_the_round_flies_with_a_finite_heading() {
        let (first, _) = fire_pitched(10.0, false);

        let trace = first.expect("a round flew");
        assert!(trace.from.is_finite(), "{trace:?}");
        assert!(
            trace.heading.is_finite() && trace.heading.length() > 0.0,
            "{trace:?}"
        );
        assert!(trace.heading.normalize().y > 0.99, "{trace:?}");
    }

    #[test]
    fn looking_straight_up_a_simple_shot_is_finite_and_strikes_nothing() {
        let (_, feedback) = fire_pitched(10.0, true);

        assert!(feedback.contains(&Feedback::Fired), "{feedback:?}");
        assert_eq!(impacts(&feedback), []);
        assert_eq!(hits(&feedback), []);
    }

    #[test]
    fn a_turned_and_fully_leaned_simple_shot_strikes_the_crosshair_point() {
        let mut sim = settled(
            world_with(&[
                FLOOR,
                (Vec3::new(10.0, 0.0, -10.0), Vec3::new(10.5, 4.0, 10.0)),
            ]),
            &[],
            config(),
        );
        let turn_and_lean = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: std::f32::consts::FRAC_PI_2,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        sim.tick(&turn_and_lean, DT);
        let leaning = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..40 {
            sim.tick(&leaning, DT);
        }
        sim.drain_feedback();
        assert_eq!(sim.player_lean().amount(), 1.0, "a full lean");
        let eye = sim.player_eye();

        sim.tick(
            &SearchlightCommand {
                fire: true,
                simple: true,
                ..leaning
            },
            DT,
        );

        let feedback = sim.drain_feedback();
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{feedback:?}");
        let crosshair_point = Vec3::new(10.0, eye.y, eye.z);
        assert!(
            near(struck[0], crosshair_point, 0.01),
            "struck {:?}, the crosshair is on {crosshair_point:?}",
            struck[0]
        );
    }

    #[test]
    fn a_moving_shot_scatters_around_the_muzzle_to_crosshair_line() {
        let mut config = config();
        // Narrower than the 0.01 rad between the eye line and the muzzle line at the wall, so a
        // shot scattered around the wrong line is outside the spread every time.
        config.accuracy.walk_spread = 0.005;
        // Rapid fire would widen the cone past that gap; this test is about walking spread.
        config.accuracy.per_shot = 0.0;
        let offset = level_offset(&config);
        let wall = (Vec3::new(-30.0, 0.0, 30.0), Vec3::new(30.0, 4.0, 30.5));
        let mut sim = settled(world_with(&[FLOOR, wall]), &[], config);
        let stride = |fire: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            fire,
            ..SearchlightCommand::default()
        };
        for _ in 0..10 {
            sim.tick(&stride(false), DT);
        }
        let mut shots = 0;
        let mut widest = 0.0_f32;

        for _ in 0..150 {
            sim.tick(&stride(true), DT);
            if !sim.drain_feedback().contains(&Feedback::Fired) {
                continue;
            }
            shots += 1;
            let eye = sim.player_eye();
            let line = (Vec3::new(eye.x, eye.y, 30.0) - (eye + offset)).normalize();
            let shot = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity
                .normalize();
            let angle = shot.dot(line).clamp(-1.0, 1.0).acos();
            assert!(
                angle <= sim.player_spread() + 1e-4,
                "shot {shots}: {angle} rad off the muzzle line, spread {}",
                sim.player_spread()
            );
            widest = widest.max(angle);
        }

        assert!(shots >= 30, "only {shots} shots fired");
        assert!(widest > 0.0, "a walking shot never scattered");
    }

    #[test]
    fn use_still_reaches_from_the_eye() {
        let post = |distance: f32| {
            (
                Vec3::new(-0.3, 0.0, distance),
                Vec3::new(0.3, 2.0, distance + 0.4),
            )
        };
        let sim_with_post = |distance: f32| {
            let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], &[post(distance)]);
            let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
            sim.tick(&SearchlightCommand::default(), DT);
            sim
        };
        let within = sim_with_post(1.95);
        let beyond = sim_with_post(2.1);

        let (origin, _, strike) = within
            .use_ray(USE_REACH)
            .expect("a living player has a use ray");

        assert_eq!(origin, within.player_eye());
        let strike = strike.expect("the post is within reach of the eye");
        assert!(
            (strike.distance - 1.95).abs() < 1e-3,
            "measured from the eye, not the muzzle: {}",
            strike.distance
        );
        assert_eq!(within.use_target(), Some(UseTarget::Control(0)));
        assert_eq!(beyond.control_in_reach(), None, "2.1 m from the eye");
        assert_eq!(beyond.use_target(), None);
    }
}

#[cfg(test)]
mod leader_lift_tests {
    use moho_physics::CharacterCommand;
    use searchlight_rules::{CalloutKind, Grade};

    use super::*;
    use crate::test_support::{
        DT, arena_with, mag, rifle_from, set_eye_above_centre, sim_with_groups, test_config,
    };

    use Grade::{Experienced, Novice, Professional, Rookie, Veteran};

    /// Where a group of up to three stands: the first member on the marker, the second 1.2 m
    /// east of it and the third 1.2 m west.
    const MARKER: Vec3 = Vec3::new(0.0, 0.0, 10.0);
    const BEHIND: Vec3 = Vec3::new(0.0, 0.0, 25.0);
    /// Twenty-eight metres from the marker, far beyond the 5 m sight the scenes give enemies.
    const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -18.0);

    /// Enemies that stand where they are and cannot see the player.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        set_eye_above_centre(&mut config, 0.72);
        config.enemy.sight_range = 5.0;
        config.enemy.patrol_speed = 0.0;
        config.enemy.aim_error = 0.03;
        config
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn god() -> SearchlightCommand {
        SearchlightCommand {
            god_mode: true,
            ..SearchlightCommand::default()
        }
    }

    /// One group of `grades` at the marker, the player far off, `walls` standing in the arena.
    fn group_sim(config: SimConfig, walls: &[(Vec3, Vec3)], grades: &[Grade]) -> SearchlightSim {
        let arena = arena_with(walls, FAR_PLAYER, &[MARKER], &[BEHIND]);
        sim_with_groups(arena, config, &[(0, grades)])
    }

    /// `config` with the lift reaching `range` metres.
    fn lifting_to(range: f32) -> SimConfig {
        let mut config = config();
        config.enemy.lift_range = range;
        config
    }

    fn tick_idle(sim: &mut SearchlightSim, ticks: usize) -> Vec<Feedback> {
        let mut all = Vec::new();
        for _ in 0..ticks {
            sim.tick(&idle(), DT);
            all.extend(sim.drain_feedback());
        }
        all
    }

    fn callouts(feedback: &[Feedback]) -> Vec<(CalloutKind, Vec3)> {
        feedback
            .iter()
            .filter_map(|feedback| match feedback {
                Feedback::Callout { kind, from } => Some((*kind, *from)),
                _ => None,
            })
            .collect()
    }

    fn eye_of(sim: &SearchlightSim, enemy: usize) -> Vec3 {
        sim.enemy_state(enemy)
            .unwrap_or_else(|| panic!("enemy {enemy} is not alive"))
            .eye_position()
    }

    fn effective(sim: &SearchlightSim) -> Vec<Option<Grade>> {
        (0..sim.enemy_count())
            .map(|enemy| sim.enemy_effective(enemy))
            .collect()
    }

    #[test]
    fn a_novice_beside_its_veteran_leader_fights_as_experienced() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice]);

        sim.tick(&idle(), DT);

        assert_eq!(sim.enemy_effective(1), Some(Experienced));
        assert_eq!(sim.enemy_lift(1), Some(Veteran));
        assert_eq!(
            sim.enemy_grade(1),
            Some(Novice),
            "the grade itself never changes"
        );
        assert_eq!(
            sim.enemy_effective(0),
            Some(Veteran),
            "the leader is not lifted"
        );
        assert_eq!(sim.enemy_lift(0), None);
    }

    /// Whether the segment `a` to `b` crosses the box `wall` when seen from above.
    fn crosses_wall(a: Vec3, b: Vec3, wall: (Vec3, Vec3), margin: f32) -> bool {
        let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
        for (from, to, low, high) in [
            (a.x, b.x, wall.0.x - margin, wall.1.x + margin),
            (a.z, b.z, wall.0.z - margin, wall.1.z + margin),
        ] {
            let step = to - from;
            if step.abs() < 1e-9 {
                if from < low || from > high {
                    return false;
                }
                continue;
            }
            let (near, far) = ((low - from) / step, (high - from) / step);
            enter = enter.max(near.min(far));
            leave = leave.min(near.max(far));
        }
        enter <= leave
    }

    #[test]
    fn a_wall_between_a_novice_and_its_leader_ends_the_lift() {
        // Both walk north to the waypoint behind the group; a short wall lies along their path
        // between the lanes they walk in, so for some ticks it stands between them.
        let wall = (Vec3::new(0.45, 0.0, 12.0), Vec3::new(0.5, 4.0, 14.0));
        let mut config = config();
        config.enemy.patrol_speed = 0.5;
        let mut sim = group_sim(config, &[wall], &[Veteran, Novice]);
        let mut before = (eye_of(&sim, 0), eye_of(&sim, 1));
        let mut seen = Vec::new();

        for tick in 0..150 {
            sim.tick(&idle(), DT);

            // The lift pass looks at where they stood when the tick began.
            let blocked = crosses_wall(before.0, before.1, wall, 0.0);
            let clearly = blocked == crosses_wall(before.0, before.1, wall, 0.01)
                && blocked == crosses_wall(before.0, before.1, wall, -0.01);
            if clearly {
                let expected = if blocked { Novice } else { Experienced };
                assert_eq!(
                    sim.enemy_effective(1),
                    Some(expected),
                    "tick {tick}, from {before:?}"
                );
                if blocked {
                    assert_eq!(sim.enemy_lift(1), None, "tick {tick}");
                }
                seen.push(expected);
            }
            before = (eye_of(&sim, 0), eye_of(&sim, 1));
        }

        let first_blocked = seen.iter().position(|&grade| grade == Novice);
        let last_blocked = seen.iter().rposition(|&grade| grade == Novice);
        assert_eq!(seen.first(), Some(&Experienced), "lifted before the wall");
        assert!(first_blocked.is_some(), "the wall never came between them");
        assert_eq!(
            seen.last(),
            Some(&Experienced),
            "lifted again past the wall: {last_blocked:?} of {}",
            seen.len()
        );
    }

    #[test]
    fn a_squadmate_between_member_and_leader_does_not_block_the_lift() {
        // The leader is the middle one of the three by id, east of the one on the marker.
        let mut sim = group_sim(config(), &[], &[Novice, Veteran, Novice]);

        sim.tick(&idle(), DT);

        assert_eq!(
            effective(&sim),
            [Some(Experienced), Some(Veteran), Some(Experienced)],
            "the novice west of the marker looks past the one standing between it and the leader"
        );
    }

    #[test]
    fn a_member_beyond_lift_range_is_not_lifted() {
        // The leader is the east member: the one on the marker stands near it, the west one
        // twice as far. The distances are measured from the eyes of a sim that has not ticked.
        let probe = group_sim(config(), &[], &[Novice, Veteran, Novice]);
        let near = eye_of(&probe, 0).distance(eye_of(&probe, 1));
        let far = eye_of(&probe, 2).distance(eye_of(&probe, 1));
        let margin = 0.01;
        let cases = [
            (far, [Some(Experienced), Some(Veteran), Some(Experienced)]),
            (
                far - margin,
                [Some(Experienced), Some(Veteran), Some(Novice)],
            ),
            (near, [Some(Experienced), Some(Veteran), Some(Novice)]),
            (near - margin, [Some(Novice), Some(Veteran), Some(Novice)]),
        ];

        for (range, expected) in cases {
            let mut sim = group_sim(lifting_to(range), &[], &[Novice, Veteran, Novice]);

            sim.tick(&idle(), DT);

            assert_eq!(effective(&sim), expected, "lift range {range}");
        }
    }

    #[test]
    fn killing_the_leader_ends_the_lift_on_the_next_tick() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice]);
        sim.tick(&idle(), DT);
        let lifted = sim.enemy_effective(1);

        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        sim.tick(&idle(), DT);

        assert_eq!(
            lifted,
            Some(Experienced),
            "the novice was lifted before the kill"
        );
        assert_eq!(sim.enemy_effective(1), Some(Novice));
        assert_eq!(sim.enemy_lift(1), None);
    }

    #[test]
    fn a_lifted_member_leaves_the_remains_of_its_own_grade() {
        let remains_with_rig = |id: &str, slots| Remains {
            rig: Some(Rig::new(
                ItemId::new(id),
                &crate::test_support::rig_spec(slots),
            )),
            ..Remains::default()
        };
        let novice_remains = remains_with_rig("rig_novice", 2);
        let mut config = config();
        config.enemy_remains = remains_with_rig("rig_default", 3);
        config.grade_remains.insert(Novice, novice_remains.clone());
        config
            .grade_remains
            .insert(Experienced, remains_with_rig("rig_experienced", 4));
        let mut sim = group_sim(config, &[], &[Veteran, Novice]);
        sim.tick(&idle(), DT);
        let lifted = sim.enemy_effective(1);

        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let body = sim.bodies().get(&1).expect("the novice left a body");
        assert_eq!(lifted, Some(Experienced), "it was fighting as experienced");
        assert_eq!(body.grade, Some(Novice));
        assert_eq!(body.remains, novice_remains);
    }

    #[test]
    fn the_leader_of_a_group_never_lifts_another_group() {
        let markers = [MARKER, MARKER + Vec3::new(3.0, 0.0, 0.0)];
        let arena = arena_with(&[], FAR_PLAYER, &markers, &[BEHIND]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
        sim.spawn_enemy(0, Veteran).expect("the marker is free");
        sim.spawn_enemy(1, Novice).expect("the marker is free");

        sim.tick(&idle(), DT);

        assert_eq!(effective(&sim), [Some(Veteran), Some(Novice)]);
        assert_eq!(sim.enemy_lift(1), None);
    }

    #[test]
    fn killing_the_leader_queues_a_leader_down_callout_from_a_survivor() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);
        sim.tick(&idle(), DT);
        sim.drain_feedback();

        sim.kill_enemy(0);
        let feedback = tick_idle(&mut sim, 1);

        assert_eq!(
            callouts(&feedback),
            [(CalloutKind::LeaderDown, eye_of(&sim, 2))],
            "the experienced survivor, the best living grade, calls from its eye: {feedback:?}"
        );
        assert!(feedback.contains(&Feedback::EnemyDied { target: 0 }));
    }

    #[test]
    fn killing_a_member_other_than_the_leader_calls_nothing() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);

        sim.kill_enemy(1);
        let feedback = tick_idle(&mut sim, 3);

        assert!(feedback.contains(&Feedback::EnemyDied { target: 1 }));
        assert_eq!(callouts(&feedback), []);
    }

    #[test]
    fn the_callout_is_made_once_not_once_per_later_tick() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice]);
        sim.kill_enemy(0);

        let feedback = tick_idle(&mut sim, 20);

        assert_eq!(callouts(&feedback).len(), 1, "{feedback:?}");
    }

    #[test]
    fn after_the_leader_dies_no_member_is_lifted() {
        let mut sim = group_sim(config(), &[], &[Professional, Veteran, Novice]);
        sim.tick(&idle(), DT);
        let before = effective(&sim);

        sim.kill_enemy(0);
        tick_idle(&mut sim, 3);

        assert_eq!(
            before,
            [Some(Professional), Some(Professional), Some(Experienced)],
            "the lift was on before the kill"
        );
        assert_eq!(
            effective(&sim)[1..],
            [Some(Veteran), Some(Novice)],
            "the veteran survivor lifts no one, and the novice stays a novice"
        );
        assert_eq!(sim.enemy_lift(1), None);
        assert_eq!(sim.enemy_lift(2), None);
    }

    #[test]
    fn a_group_of_one_lifts_nobody_and_calls_nothing_when_it_dies() {
        let mut sim = group_sim(config(), &[], &[Novice]);
        sim.tick(&idle(), DT);
        let alone = (sim.enemy_effective(0), sim.enemy_lift(0));

        sim.kill_enemy(0);
        let feedback = tick_idle(&mut sim, 3);

        assert_eq!(alone, (Some(Novice), None));
        assert!(feedback.contains(&Feedback::EnemyDied { target: 0 }));
        assert_eq!(callouts(&feedback), []);
    }

    #[test]
    fn a_group_wiped_out_on_one_tick_calls_nothing() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);
        for enemy in 0..3 {
            sim.kill_enemy(enemy);
        }

        let feedback = tick_idle(&mut sim, 3);

        assert_eq!(callouts(&feedback), []);
        assert_eq!(sim.enemies_alive(), 0);
    }

    #[test]
    fn a_leader_and_a_member_dying_on_one_tick_leave_the_call_to_a_survivor() {
        // The member that dies with the leader is the better grade of the two others, and sits
        // either after the leader or before it in the order deaths are applied.
        let cases: [([Grade; 3], [usize; 2]); 2] = [
            ([Veteran, Experienced, Novice], [0, 1]),
            ([Experienced, Veteran, Novice], [1, 0]),
        ];

        for (grades, dying) in cases {
            let mut sim = group_sim(config(), &[], &grades);
            for enemy in dying {
                sim.kill_enemy(enemy);
            }

            let feedback = tick_idle(&mut sim, 1);

            assert_eq!(
                callouts(&feedback),
                [(CalloutKind::LeaderDown, eye_of(&sim, 2))],
                "{grades:?} with {dying:?} dying: {feedback:?}"
            );
        }
    }

    /// A trigger pull with the player turned to pass `wide` metres to the -x side of the floor
    /// point `at`.
    fn pull_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
        let from = sim.player().position;
        let distance = Vec2::new(at.x - from.x, at.z - from.z).length();
        let bearing = (at.x - from.x).atan2(at.z - from.z) - (wide / distance).asin();
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: bearing - sim.player().yaw,
                ..CharacterCommand::default()
            },
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn near_misses_of(sim: &SearchlightSim, enemy: usize) -> u32 {
        sim.targets[sim.dummy_count + enemy].near_misses
    }

    /// The near misses the member east of the marker has after two rounds pass 0.8 m east of it,
    /// with the lift reaching `range`.
    fn near_misses_after_two_rounds(range: f32) -> u32 {
        let mut config = lifting_to(range);
        // Nobody wakes, so nobody moves out of the rounds' way.
        config.enemy.wake_min_ticks = 1_000;
        config.enemy.wake_max_ticks = 1_000;
        let arena = arena_with(&[], Vec3::ZERO, &[MARKER], &[BEHIND]);
        let mut sim = sim_with_groups(arena, config, &[(0, &[Veteran, Novice])]);
        let member = sim.enemy_state(1).expect("the member stands").position;
        let first = pull_past(&sim, member, -0.8);
        let again = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&first, DT);
        for _ in 0..40 {
            if near_misses_of(&sim, 1) >= 1 {
                break;
            }
            sim.tick(&idle(), DT);
        }
        assert_eq!(
            near_misses_of(&sim, 1),
            1,
            "the first round passed the member"
        );
        tick_idle(&mut sim, 12);
        sim.tick(&again, DT);
        for _ in 0..40 {
            if near_misses_of(&sim, 1) != 1 {
                break;
            }
            sim.tick(&idle(), DT);
        }
        near_misses_of(&sim, 1)
    }

    #[test]
    fn a_lifted_member_counts_near_misses_at_its_effective_grade() {
        // A novice puts itself under fire on its third near miss, an experienced on its second,
        // and the count then starts over.
        let lifted = near_misses_after_two_rounds(10.0);
        let alone = near_misses_after_two_rounds(0.0);

        assert_eq!(
            lifted, 0,
            "lifted to experienced, two near misses were enough"
        );
        assert_eq!(
            alone, 2,
            "a novice out of the lift is two short of its three"
        );
    }

    /// The player 10 m south of a group at the marker that faces him and fires, with every shot
    /// scattered by a wide aim error.
    fn duel_config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        set_eye_above_centre(&mut config, 0.72);
        config.enemy.reaction_ticks = 30;
        config.enemy.cooldown_ticks = 12;
        config.enemy.aim_error = 0.03;
        config.enemy.seed = 11;
        config
    }

    fn duel(config: SimConfig, grades: &[Grade]) -> SearchlightSim {
        let arena = arena_with(&[], Vec3::ZERO, &[MARKER], &[Vec3::new(0.0, 0.0, 6.0)]);
        sim_with_groups(arena, config, &[(0, grades)])
    }

    fn duel_feedback(config: SimConfig, grades: &[Grade], ticks: usize) -> Vec<Vec<Feedback>> {
        let mut sim = duel(config, grades);
        (0..ticks)
            .map(|_| {
                sim.tick(&god(), DT);
                sim.drain_feedback()
            })
            .collect()
    }

    fn shot_ticks(feedback: &[Vec<Feedback>], target: u16) -> Vec<usize> {
        feedback
            .iter()
            .enumerate()
            .filter(|(_, tick)| {
                tick.iter()
                    .any(|fb| matches!(fb, Feedback::EnemyFired { target: t, .. } if *t == target))
            })
            .map(|(at, _)| at)
            .collect()
    }

    #[test]
    fn a_lifted_member_fires_at_its_effective_cadence() {
        let lifted = duel_feedback(duel_config(), &[Veteran, Novice], 250);
        let mut unlifted_config = duel_config();
        unlifted_config.enemy.lift_range = 0.0;
        let alone = duel_feedback(unlifted_config, &[Veteran, Novice], 250);

        let gaps = |ticks: &[usize]| -> Vec<usize> {
            ticks.windows(2).map(|pair| pair[1] - pair[0]).collect()
        };
        let lifted_gaps = gaps(&shot_ticks(&lifted, 1));
        let alone_gaps = gaps(&shot_ticks(&alone, 1));

        assert!(lifted_gaps.len() >= 3, "{lifted_gaps:?}");
        assert!(alone_gaps.len() >= 3, "{alone_gaps:?}");
        assert!(
            lifted_gaps.iter().all(|&gap| gap == 12),
            "an experienced cadence of 12: {lifted_gaps:?}"
        );
        assert!(
            alone_gaps.iter().all(|&gap| gap == 18),
            "a novice cadence of 18: {alone_gaps:?}"
        );
    }

    #[test]
    fn a_lifted_member_fights_exactly_as_an_unlifted_member_of_its_effective_grade() {
        // A lifted rookie fights as a novice, so a fight with a novice standing alone from the
        // lift is the same fight, shot for shot and draw for draw.
        let mut no_lift = duel_config();
        no_lift.enemy.lift_range = 0.0;
        let lifted_rookie = duel_feedback(duel_config(), &[Experienced, Rookie], 200);
        let plain_novice = duel_feedback(no_lift.clone(), &[Experienced, Novice], 200);
        let plain_rookie = duel_feedback(no_lift, &[Experienced, Rookie], 200);

        assert!(
            shot_ticks(&plain_novice, 1).len() >= 3,
            "the member fires: {:?}",
            shot_ticks(&plain_novice, 1)
        );
        let hit_parts = |feedback: &[Vec<Feedback>]| -> Vec<(usize, BodyPart)> {
            feedback
                .iter()
                .enumerate()
                .flat_map(|(tick, fbs)| {
                    fbs.iter().filter_map(move |fb| match fb {
                        Feedback::PlayerHit { part, .. } => Some((tick, *part)),
                        _ => None,
                    })
                })
                .collect()
        };
        for target in [0, 1] {
            assert_eq!(
                shot_ticks(&lifted_rookie, target),
                shot_ticks(&plain_novice, target),
                "the shot ticks of member {target}"
            );
        }
        assert_eq!(hit_parts(&lifted_rookie), hit_parts(&plain_novice));
        assert_ne!(
            shot_ticks(&lifted_rookie, 1),
            shot_ticks(&plain_rookie, 1),
            "the lift changed the member's cadence, so the comparison above is not vacuous"
        );
    }

    #[test]
    fn the_lift_draws_nothing_from_any_stream() {
        let mut lifted = group_sim(config(), &[], &[Veteran, Novice, Novice]);
        let mut unlifted = group_sim(lifting_to(0.0), &[], &[Veteran, Novice, Novice]);

        let lifted_feedback = tick_idle(&mut lifted, 60);
        let unlifted_feedback = tick_idle(&mut unlifted, 60);

        assert_eq!(
            effective(&lifted),
            [Some(Veteran), Some(Experienced), Some(Experienced)],
            "the lift was applied throughout"
        );
        assert_eq!(
            effective(&unlifted),
            [Some(Veteran), Some(Novice), Some(Novice)]
        );
        assert_eq!(lifted_feedback, unlifted_feedback);
        assert_eq!(lifted.rng, unlifted.rng);
        assert_eq!(lifted.group_rng, unlifted.group_rng);
        assert_eq!(lifted.player_rng, unlifted.player_rng);
    }

    #[test]
    fn a_member_regains_the_lift_on_the_first_tick_it_is_back_in_range() {
        // The two novices converge on the waypoint, so the west one starts 2.4 m from the
        // leader east of the marker, out of a 2 m lift range, and closes to within it.
        let mut config = lifting_to(2.0);
        config.enemy.patrol_speed = 0.5;
        let mut sim = group_sim(config, &[], &[Novice, Veteran, Novice]);
        let eyes = |sim: &SearchlightSim| [eye_of(sim, 1), eye_of(sim, 2)];
        let mut before = eyes(&sim);
        let mut seen = Vec::new();

        for tick in 0..100 {
            sim.tick(&idle(), DT);

            // The lift pass measures where they stood when the tick began.
            let near = before[0].distance(before[1]);
            let expected = if near <= 2.0 { Experienced } else { Novice };
            if (near - 2.0).abs() > 1e-3 {
                assert_eq!(
                    sim.enemy_effective(2),
                    Some(expected),
                    "tick {tick}, {near} m from the leader"
                );
                seen.push(expected);
            }
            before = eyes(&sim);
        }

        assert_eq!(seen.first(), Some(&Novice), "out of range at the start");
        assert_eq!(seen.last(), Some(&Experienced), "back in range at the end");
    }

    #[test]
    fn a_forced_professional_group_lifts_nobody_and_is_led_by_its_lowest_id() {
        let mut sim = group_sim(config(), &[], &[Professional; 3]);

        sim.tick(&idle(), DT);

        assert_eq!(effective(&sim), [Some(Professional); 3]);
        assert_eq!(
            sim.groups
                .get(GroupId(0))
                .map(searchlight_rules::Group::leader),
            Some(MemberId(0))
        );
        assert_eq!(sim.enemy_lift(0), None);
    }

    #[test]
    fn the_leader_down_callout_is_made_once_as_the_rest_of_the_group_dies() {
        let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced, Novice]);
        sim.kill_enemy(0);
        sim.kill_enemy(1);
        let first = tick_idle(&mut sim, 1);
        sim.kill_enemy(2);
        let second = tick_idle(&mut sim, 1);
        let rest = tick_idle(&mut sim, 5);

        assert_eq!(callouts(&first).len(), 1, "{first:?}");
        assert!(second.contains(&Feedback::EnemyDied { target: 2 }));
        assert_eq!(
            callouts(&second),
            [],
            "the caller's own death calls nothing"
        );
        assert_eq!(callouts(&rest), []);
    }
}

#[cfg(test)]
mod enemy_body_tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::test_support::{DT, arena_with, enemy_body_model, mag, rifle_from, test_config};

    /// The player's spot far from the walker, which is too far off its route to notice.
    const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -20.0);
    /// An enemy whose only waypoint is ten metres to +X, so it walks that way, facing +X.
    const WALKER: Vec3 = Vec3::new(3.0, 0.0, 4.0);
    const WALKER_GOAL: Vec3 = Vec3::new(13.0, 0.0, 4.0);

    fn config() -> SimConfig {
        test_config(rifle_from(mag(30, 30)), vec![])
    }

    /// A config whose enemies are too short-sighted to ever notice the player.
    fn unaware() -> SimConfig {
        let mut config = config();
        config.enemy.sight_range = 0.5;
        config
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn god_mode() -> SearchlightCommand {
        SearchlightCommand {
            god_mode: true,
            ..SearchlightCommand::default()
        }
    }

    fn restart() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    fn walker_arena() -> Arc<Arena> {
        arena_with(&[], FAR_PLAYER, &[WALKER], &[WALKER_GOAL])
    }

    fn with_body(arena: Arc<Arena>, config: SimConfig) -> (SearchlightSim, Arc<moho_level::Model>) {
        let model = enemy_body_model();
        let sim = SearchlightSim::start(arena, config).with_enemy_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        (sim, model)
    }

    fn tick_n(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(command, DT);
        }
    }

    fn animator_of(sim: &SearchlightSim, index: usize) -> &Animator {
        sim.enemy_animator(index)
            .unwrap_or_else(|| panic!("enemy {index} has an animator"))
    }

    fn clip_of(model: &moho_level::Model, animator: &Animator) -> String {
        model.clips()[animator.base().clip()]
            .name()
            .expect("the clip is named")
            .to_owned()
    }

    fn idle_duration(model: &moho_level::Model) -> f32 {
        let clip = model.clip("rifle_idle").expect("the body has rifle_idle");
        model.clips()[clip].duration()
    }

    /// Where enemy number `number` starts its idle: its number times 0.618 clips in, wrapped.
    fn phase(number: u16, duration: f32) -> f32 {
        (f32::from(number) * 0.618 * duration).rem_euclid(duration)
    }

    fn flat_speed(sim: &SearchlightSim, index: usize) -> f32 {
        let velocity = sim.enemy_state(index).expect("the enemy lives").velocity;
        Vec2::new(velocity.x, velocity.z).length()
    }

    #[test]
    fn a_patrolling_enemy_plays_rifle_walk_and_a_still_one_rifle_idle() {
        let (mut walker, model) = with_body(walker_arena(), unaware());
        let duel = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let (mut standing, _) = with_body(duel, config());
        assert_eq!(clip_of(&model, animator_of(&walker, 0)), "rifle_idle");
        assert_eq!(clip_of(&model, animator_of(&standing, 0)), "rifle_idle");

        let mut switched = false;
        for _ in 0..60 {
            walker.tick(&idle(), DT);
            if clip_of(&model, animator_of(&walker, 0)) == "rifle_walk" {
                switched = true;
                break;
            }
        }
        assert!(
            switched,
            "the patrolling enemy never switched to rifle_walk"
        );
        tick_n(&mut walker, &idle(), 30);
        tick_n(&mut standing, &god_mode(), 30);

        let walking = animator_of(&walker, 0);
        assert_eq!(clip_of(&model, walking), "rifle_walk");
        assert_eq!(walking.base().playback(), Playback::Loop);
        assert!(
            walking.base().time() > 0.3,
            "the walk plays on and is not restarted every tick: {}",
            walking.base().time()
        );
        assert!(flat_speed(&standing, 0) < 0.1, "the engaged enemy stands");
        let still = animator_of(&standing, 0);
        assert_eq!(clip_of(&model, still), "rifle_idle");
        assert_eq!(still.base().playback(), Playback::Loop);
    }

    /// A low wall that stops a ray to the hide height but not a level shot, and the point behind it
    /// as the player at the origin sees it: cover four metres from the enemy at ten metres.
    const COVER_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
    const COVER_POINT: Vec3 = Vec3::new(4.0, 0.0, 10.0);

    #[test]
    fn an_enemy_running_to_cover_plays_the_band_clip_at_its_stride_rate() {
        let mut arena = (*arena_with(
            &[COVER_WALL],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        ))
        .clone();
        arena.covers = vec![COVER_POINT];
        let mut config = config();
        crate::test_support::set_eye_above_centre(&mut config, 0.72);
        config.enemy.damage = 1;
        config.body.max_health = 1_000_000;
        let (mut sim, model) = with_body(Arc::new(arena), config);
        let pull = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut running = Vec::new();

        sim.tick(&pull, DT);
        for _ in 0..240 {
            sim.tick(&idle(), DT);
            let speed = flat_speed(&sim, 0);
            if speed > 3.9 {
                let animator = animator_of(&sim, 0);
                running.push((speed, clip_of(&model, animator), animator.base().speed()));
            }
        }

        assert!(
            running.len() >= 5,
            "the enemy hit by the player never ran at its top speed: {running:?}"
        );
        let stride = crate::body::stride_speed(&model, "rifle_jog_slow")
            .expect("the placeholder body strides rifle_jog_slow");
        for (speed, clip, rate) in running {
            assert_eq!(clip, "rifle_jog_slow", "at {speed} m/s");
            assert!(
                (rate - speed / stride).abs() < 0.02,
                "at {speed} m/s the enemy plays at {rate}, its stride calls for {}",
                speed / stride
            );
        }
    }

    /// A player on a 4 m ledge, ten metres in front of an enemy that walks towards it.
    fn ledge_arena() -> Arc<Arena> {
        arena_with(
            &[(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 4.0, 1.0))],
            Vec3::new(0.0, 4.0, 0.0),
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, -6.0)],
        )
    }

    #[test]
    fn an_enemy_that_sees_the_player_on_a_ledge_pitches_its_aim_chain_up() {
        let (mut sim, _) = with_body(ledge_arena(), config());
        let mut fired = false;

        for _ in 0..40 {
            sim.tick(&god_mode(), DT);
            fired |= sim
                .drain_feedback()
                .iter()
                .any(|feedback| matches!(feedback, Feedback::EnemyFired { .. }));
        }

        assert!(fired, "the enemy must see the player on the ledge");
        let state = sim.enemy_state(0).expect("the enemy lives");
        let aim = sim.player_aim_point();
        let eye = state.eye_position();
        let wanted = atan2(aim.y - eye.y, flat_distance(eye, aim));
        assert!(wanted > 0.2, "the ledge is above the enemy: {wanted}");
        assert!(
            (state.pitch - wanted).abs() < 0.01,
            "the enemy aims at the player: pitch {} for {wanted}",
            state.pitch
        );
        let chain = animator_of(&sim, 0).aim_pitch();
        let expected = body_pitch(state.pitch, sim.held_body_tuning());
        assert!(chain > 0.2, "the aim chain tilts up: {chain}");
        assert!(
            (chain - expected).abs() < 1e-5,
            "the chain follows the state's pitch: {chain} for {expected}"
        );
    }

    #[test]
    fn a_killed_enemy_leaves_a_body_playing_death_once_at_its_yaw() {
        // Spawns facing +X beside its first waypoint, then turns towards +Z for the second.
        let arena = arena_with(
            &[],
            FAR_PLAYER,
            &[Vec3::new(11.0, 0.0, 4.0)],
            &[WALKER_GOAL, Vec3::new(13.0, 0.0, 14.0)],
        );
        let (mut sim, model) = with_body(arena, unaware());
        let spawn_yaw = sim.enemy_state(0).expect("the enemy lives").yaw;
        let mut yaw = spawn_yaw;
        for _ in 0..600 {
            sim.tick(&idle(), DT);
            yaw = sim.enemy_state(0).expect("the enemy lives").yaw;
            if (0.3..1.0).contains(&yaw) {
                break;
            }
        }
        assert!((0.3..1.0).contains(&yaw), "the enemy never turned: {yaw}");
        assert!((spawn_yaw - FRAC_PI_2).abs() < 0.01, "{spawn_yaw}");

        sim.kill_enemy(0);
        sim.tick(&idle(), DT);

        let body = &sim.bodies()[&0];
        let one_turn = unaware().enemy.turn_rate * DT;
        assert!(
            (body.yaw - yaw).abs() <= one_turn + 1e-3,
            "the body lies at {}, the enemy faced {yaw}",
            body.yaw
        );
        assert!(
            (body.yaw - spawn_yaw).abs() > 0.5,
            "the body lies at its spawn yaw {}",
            body.yaw
        );
        let dying = body.animator.as_ref().expect("a body plays its death");
        assert_eq!(clip_of(&model, dying), "death");
        assert_eq!(dying.base().playback(), Playback::Once);
        assert!(
            dying.base().time() < 2.0 * DT,
            "the death starts when the enemy dies: {}",
            dying.base().time()
        );
        assert!(
            sim.enemy_animator(0).is_none(),
            "a dead enemy plays nothing"
        );
        let start = dying.pose(&model);
        let duration = model.clips()[dying.base().clip()].duration();
        assert!(duration > 0.2, "{duration}");

        let mut ended = false;
        for _ in 0..600 {
            sim.tick(&idle(), DT);
            let animator = sim.bodies()[&0].animator.as_ref().expect("still a body");
            if animator.base().is_finished(&model) {
                ended = true;
                break;
            }
        }
        assert!(ended, "the death never ended");
        let last = sim.bodies()[&0]
            .animator
            .as_ref()
            .expect("a body")
            .pose(&model);
        tick_n(&mut sim, &idle(), 30);

        let held = sim.bodies()[&0].animator.as_ref().expect("a body");
        assert_eq!(held.base().playback(), Playback::Once);
        assert_eq!(held.base().time(), duration, "it holds the clip's end");
        assert_eq!(held.pose(&model), last, "it holds its last pose");
        assert_ne!(last, start, "the death moved the body");
    }

    /// Everything the sim keeps of the enemies' and the bodies' playback, in enemy order.
    fn playback(
        sim: &SearchlightSim,
        enemies: usize,
    ) -> (Vec<Option<Animator>>, Vec<Option<Animator>>) {
        let living = (0..enemies)
            .map(|index| sim.enemy_animator(index).cloned())
            .collect();
        let dead = (0..enemies)
            .map(|index| {
                u16::try_from(index)
                    .ok()
                    .and_then(|number| sim.bodies().get(&number))
                    .and_then(|body| body.animator.clone())
            })
            .collect();
        (living, dead)
    }

    #[test]
    fn two_runs_of_the_same_commands_give_equal_enemy_and_body_animators_every_tick() {
        let arena = || {
            arena_with(
                &[],
                FAR_PLAYER,
                &[WALKER, Vec3::new(-3.0, 0.0, 4.0), Vec3::new(-9.0, 0.0, 4.0)],
                &[WALKER_GOAL],
            )
        };
        let (mut first, _) = with_body(arena(), unaware());
        let (mut second, _) = with_body(arena(), unaware());
        let mut seen = Vec::new();

        for tick in 0..150 {
            if tick == 60 {
                first.kill_enemy(0);
                second.kill_enemy(0);
            }
            first.tick(&idle(), DT);
            second.tick(&idle(), DT);

            let a = playback(&first, 3);
            let b = playback(&second, 3);
            assert_eq!(a, b, "tick {tick}");
            assert!(a.0[1].is_some() && a.0[2].is_some(), "tick {tick}");
            seen.push(a);
        }

        let last = seen.last().expect("the run ticked");
        assert!(last.0[0].is_none(), "enemy 0 died");
        assert!(last.1[0].is_some(), "and left a body playing");
        assert!(
            seen.windows(2).any(|pair| pair[0].0[1] != pair[1].0[1]),
            "the living enemies' playback never advanced"
        );
        assert!(
            seen.windows(2).any(|pair| pair[0].1[0] != pair[1].1[0]),
            "the body's playback never advanced"
        );
    }

    fn row_arena() -> Arc<Arena> {
        arena_with(
            &[],
            FAR_PLAYER,
            &[
                Vec3::new(-9.0, 0.0, 4.0),
                Vec3::new(-3.0, 0.0, 4.0),
                Vec3::new(3.0, 0.0, 4.0),
                Vec3::new(9.0, 0.0, 4.0),
            ],
            &[WALKER_GOAL],
        )
    }

    #[test]
    fn enemies_start_their_idle_at_different_phases_that_repeat_run_to_run() {
        let (sim, model) = with_body(row_arena(), unaware());
        let duration = idle_duration(&model);

        for (index, fraction) in [0.0, 0.618, 0.236, 0.854].into_iter().enumerate() {
            let animator = animator_of(&sim, index);

            assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
            assert_eq!(animator.base().playback(), Playback::Loop, "enemy {index}");
            let time = animator.base().time();
            assert!(
                (time - fraction * duration).abs() < 1e-3,
                "enemy {index} starts at {time}, not {}",
                fraction * duration
            );
        }
    }

    #[test]
    fn enemies_spawned_after_the_body_was_set_start_idle_at_their_phase() {
        let model = enemy_body_model();
        let arena = row_arena();
        let mut sim = SearchlightSim::with_start(arena, unaware(), Start::Empty).with_enemy_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        let duration = idle_duration(&model);

        sim.spawn_enemy(1, Grade::default())
            .expect("marker 1 is free");
        sim.spawn_enemy(3, Grade::default())
            .expect("marker 3 is free");

        for (index, number) in [(0, 0), (1, 1)] {
            let animator = animator_of(&sim, index);
            assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
            assert!(
                (animator.base().time() - phase(number, duration)).abs() < 1e-3,
                "enemy {index}: {}",
                animator.base().time()
            );
        }
    }

    #[test]
    fn a_restart_gives_respawned_enemies_fresh_idle_animators_and_clears_bodies() {
        let arena = arena_with(
            &[],
            FAR_PLAYER,
            &[WALKER, Vec3::new(-3.0, 0.0, 4.0)],
            &[WALKER_GOAL],
        );
        let (mut sim, model) = with_body(arena, unaware());
        let duration = idle_duration(&model);
        tick_n(&mut sim, &idle(), 40);
        assert_eq!(clip_of(&model, animator_of(&sim, 1)), "rifle_walk");
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        assert!(sim.bodies()[&0].animator.is_some(), "the death plays");
        sim.kill_player();
        sim.tick(&idle(), DT);

        sim.tick(&restart(), DT);

        assert!(sim.bodies().is_empty());
        assert_eq!(sim.enemy_count(), 2);
        for (index, number) in [(0, 0), (1, 1)] {
            let animator = animator_of(&sim, index);
            assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
            assert_eq!(animator.base().playback(), Playback::Loop, "enemy {index}");
            assert!(
                (animator.base().time() - phase(number, duration)).abs() < 1e-3,
                "enemy {index} restarts at its phase: {}",
                animator.base().time()
            );
            assert_eq!(animator.aim_pitch(), 0.0, "enemy {index}");
        }
    }

    #[test]
    fn an_enemy_aiming_beyond_the_pitch_limit_holds_the_limit_without_oscillating() {
        // The player falls from 80 m, which an enemy half a metre off its line aims almost
        // straight up at.
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 80.0, 0.0),
            &[Vec3::new(0.5, 0.0, 0.0)],
            &[Vec3::new(-10.0, 0.0, 0.0)],
        );
        let mut config = config();
        config.enemy.sight_range = 200.0;
        let (mut sim, _) = with_body(arena, config);
        let limit = moho_physics::PITCH_LIMIT;
        let mut pitches = Vec::new();

        for _ in 0..100 {
            sim.tick(&god_mode(), DT);
            let state = sim.enemy_state(0).expect("the enemy lives");
            let chain = animator_of(&sim, 0).aim_pitch();
            let expected = body_pitch(state.pitch, sim.held_body_tuning());
            assert!((chain - expected).abs() < 1e-5, "{chain} for {expected}");
            pitches.push(state.pitch);
        }

        let aim = sim.player_aim_point();
        let eye = sim.enemy_state(0).expect("the enemy lives").eye_position();
        assert!(
            atan2(aim.y - eye.y, flat_distance(eye, aim)) > limit,
            "the player is steeper than the limit"
        );
        assert!(
            pitches.iter().all(|pitch| pitch.abs() <= limit + 1e-6),
            "{pitches:?}"
        );
        for pitch in &pitches[30..] {
            assert!((pitch - limit).abs() < 1e-5, "{pitch} is not the limit");
        }
    }

    #[test]
    fn a_second_body_starts_its_own_death_and_the_first_runs_to_its_end_and_holds() {
        let arena = arena_with(
            &[],
            FAR_PLAYER,
            &[WALKER, Vec3::new(-3.0, 0.0, 4.0)],
            &[WALKER_GOAL],
        );
        let (mut sim, model) = with_body(arena, unaware());
        tick_n(&mut sim, &idle(), 10);
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        let first_time =
            |sim: &SearchlightSim| sim.bodies()[&0].animator.as_ref().unwrap().base().time();
        assert_eq!(first_time(&sim), 0.0);

        sim.kill_enemy(1);
        sim.tick(&idle(), DT);

        let second = sim.bodies()[&1].animator.as_ref().expect("a second body");
        assert_eq!(clip_of(&model, second), "death");
        assert_eq!(second.base().time(), 0.0, "the second death starts at 0");
        assert!((first_time(&sim) - DT).abs() < 1e-6, "{}", first_time(&sim));
        let duration = model.clips()[second.base().clip()].duration();
        tick_n(&mut sim, &idle(), 600);
        let end = sim.bodies()[&0]
            .animator
            .as_ref()
            .expect("body 0")
            .pose(&model);
        tick_n(&mut sim, &idle(), 20);
        for number in [0, 1] {
            let animator = sim.bodies()[&number].animator.as_ref().expect("a body");
            assert_eq!(
                animator.base().time(),
                duration,
                "body {number} holds the end"
            );
        }
        let held = sim.bodies()[&0]
            .animator
            .as_ref()
            .expect("body 0")
            .pose(&model);
        assert_eq!(held, end);
    }

    #[test]
    fn enemies_spawned_after_a_kill_resolve_by_their_own_index_and_a_dead_index_has_none() {
        let model = enemy_body_model();
        let mut sim = SearchlightSim::with_start(row_arena(), unaware(), Start::Empty)
            .with_enemy_body(
                Arc::clone(&model),
                crate::test_support::measured_gaits(&model),
            );
        let duration = idle_duration(&model);
        sim.spawn_enemy(0, Grade::default())
            .expect("marker 0 is free");
        sim.spawn_enemy(1, Grade::default())
            .expect("marker 1 is free");
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);

        sim.spawn_enemy(2, Grade::default())
            .expect("marker 2 is free");
        sim.spawn_enemy(3, Grade::default())
            .expect("marker 3 is free");

        assert!(
            sim.enemy_animator(0).is_none(),
            "the dead enemy plays nothing"
        );
        assert_eq!(sim.bodies().keys().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(
            clip_of(&model, sim.bodies()[&0].animator.as_ref().expect("a body")),
            "death"
        );
        for (index, number) in [(2, 2), (3, 3)] {
            let animator = animator_of(&sim, index);
            assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
            assert!(
                (animator.base().time() - phase(number, duration)).abs() < 1e-3,
                "enemy {index}: {}",
                animator.base().time()
            );
        }
        assert!(sim.enemy_animator(1).is_some());
        assert!(sim.enemy_animator(4).is_none());
        assert_ne!(
            animator_of(&sim, 2).base().time(),
            animator_of(&sim, 3).base().time()
        );
    }

    #[test]
    fn a_standing_enemys_idle_advances_exactly_one_tick_of_time_per_tick() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(2.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let (mut sim, model) = with_body(arena, config());
        let duration = idle_duration(&model);
        let ticks = 400;

        tick_n(&mut sim, &god_mode(), ticks);

        for (index, number) in [(0, 0), (1, 1)] {
            assert!(flat_speed(&sim, index) < 0.1, "enemy {index} stands");
            let animator = animator_of(&sim, index);
            assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
            let want = (phase(number, duration) + ticks as f32 * DT).rem_euclid(duration);
            let gap = (animator.base().time() - want).abs();
            assert!(
                gap.min(duration - gap) < 1e-3,
                "enemy {index}: {} for {want}",
                animator.base().time()
            );
        }
    }

    #[test]
    fn enemy_animator_indexes_enemies_after_the_dummies_and_stops_at_the_last_enemy() {
        let mut arena = (*arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(2.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        ))
        .clone();
        arena.dummy_spawns = vec![Vec3::new(-6.0, 0.0, 6.0), Vec3::new(-8.0, 0.0, 6.0)];
        let (sim, model) = with_body(Arc::new(arena), config());
        let duration = idle_duration(&model);

        let first = animator_of(&sim, 0).base().time();
        let second = animator_of(&sim, 1).base().time();

        assert_eq!(sim.enemy_count(), 2);
        assert!(
            (first - phase(2, duration)).abs() < 1e-3,
            "enemy 0 is target 2: {first}"
        );
        assert!(
            (second - phase(3, duration)).abs() < 1e-3,
            "enemy 1 is target 3: {second}"
        );
        assert!(sim.enemy_animator(2).is_none());
    }
}

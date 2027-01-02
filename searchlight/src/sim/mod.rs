//! The fixed-tick simulation: player, rifle, dummies and the feedback they produce.
//! It holds no renderer, audio or UI handle.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use glam::Vec3;
use moho_core::rng::SimRng;
use moho_level::NavMesh;
use moho_physics::{
    CharacterBody, CharacterHandle, CharacterSpawn, CharacterState, HitVolume, MoveSettings,
    PhysicsWorld,
};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::arena::{Arena, FLIGHT_MARGIN, SETTLE_DT};
use crate::brain::EnemyTuning;
use crate::held_pose::{HeldPose, HeldPoseEase};
use crate::input::SearchlightCommand;
use crate::ladder::LadderTuning;
use crate::round::RoundInFlight;
use crate::tag::SurfaceTag;
use crate::tuning::{
    SHIPPED_BODY, SHIPPED_SPRINT_POSE, SHIPPED_WORK_POSE, WORK_LOWER_TICKS, WORK_RETURN_TICKS,
    charge_pose_for, low_ready_for,
};

mod body;
mod check;
mod enemies;
mod enemy_bodies;
mod hit_volumes;
mod inventory;
mod ladder;
mod loot;
mod movement;
mod readout;
mod rounds;
mod spawn;
mod stance;
#[cfg(test)]
mod test_fixtures;
mod weapon;

use self::body::{PlayerBody, standing_or_crouching_only};
use self::enemies::{Target, new_target};
use self::enemy_bodies::enemy_animator_for;
use self::hit_volumes::body_volumes;
pub(crate) use self::hit_volumes::dummy_hit_volumes_of;
pub use self::hit_volumes::{dummy_hit_volumes, player_hit_volumes};
#[cfg(test)]
use self::hit_volumes::{hip_piece, lean_volumes};
use self::inventory::Loading;
pub use self::inventory::{CarryConfig, CarrySheet};
use self::ladder::OnLadder;
use self::loot::LootState;
pub use self::loot::{DeadBody, USE_REACH, UseTarget};
pub use self::readout::{MagazineReadout, WeaponReadout};
pub use self::rounds::RoundTrace;
#[cfg(test)]
use self::rounds::next_signed;
use self::rounds::{PLAYER_SPREAD_STREAM, SPREAD_STREAM};
pub(crate) use self::spawn::dummy_at;
#[cfg(test)]
use self::spawn::nearest_waypoint;
use self::spawn::{GROUP_STREAM, Spawns, target_number};
pub use self::spawn::{SpawnError, Start};
#[cfg(test)]
use self::stance::engine_stance;
pub(crate) use self::stance::feet_of;
pub use self::stance::stand_height;
use self::stance::{StanceInput, posture, standing_centre};
use self::weapon::{Handling, Weapon, weapon_defs};
#[cfg(test)]
use crate::brain::{Brain, flat_distance};
#[cfg(test)]
use crate::shot::{ShotRay, Strike, resolve_shot};
#[cfg(test)]
use glam::Quat;
#[cfg(test)]
use glam::Vec2;
#[cfg(test)]
use moho_core::rng::StreamId;
#[cfg(test)]
use moho_core::sim_math::atan2;
#[cfg(test)]
use moho_level::anim::{Animator, Playback, Pose};
#[cfg(test)]
use moho_physics::first_person_view;

/// Radius of the shipped body's capsule, in metres; two shipped bodies touch at twice this.
pub const CAPSULE_RADIUS: f32 = SHIPPED_BODY.standing.hull.radius;

/// Tuning the simulation is built with.
#[derive(Clone, Debug)]
pub struct SimConfig {
    pub move_settings: MoveSettings,
    /// The player's sprinting speed in m/s, before load and lean scale it, as
    /// `move_settings.max_speed` is the jog speed.
    pub sprint_speed: f32,
    /// The player's walking speed in m/s, used while any part of the move is backward or Walk is
    /// on, before load and lean scale it.
    pub walk_speed: f32,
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
    /// How the player climbs a ladder and from where one can be got on.
    pub ladder: LadderTuning,
    /// When the player's held body walks and how far it pitches with the view.
    pub held_body: HeldBodyTuning,
    /// How wide the player's shots scatter while moving and how quickly that settles.
    pub accuracy: AccuracyTuning,
    /// Ticks one round takes to load from an ammo box.
    pub load_ticks: u32,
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
    /// How many ticks the rifle takes to lower and to raise.
    pub rifle_carry: CarryTuning,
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
    /// The player used a body: the screen opens with the body numbered `body`.
    SearchOpened { body: u16 },
    /// A control put `count` of the item `item` in the inventory.
    Given { item: ItemId, count: NonZeroU32 },
}

/// The only player the sim has; the groups keep room for four.
const PLAYER_SLOT: PlayerSlot = PlayerSlot::FIRST;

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
    /// How the rifle is carried, which decides when a pull may fire. Simulation state.
    carry: RifleCarry,
    carry_tuning: CarryTuning,
    /// Where the player's rifle sits relative to the view: it eases between shouldered and
    /// low-ready as the carry and the weapon's timed actions ask. Simulation state, so a replay
    /// draws it the same; it feeds nothing back into the rules.
    held_ease: HeldPoseEase,
    /// The work the left hand does and the work it last let go of. Simulation state the frame
    /// draws the hand from; it feeds nothing back into the rules.
    hand_work: crate::fp_body::LeftHandWork,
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
    /// Whether a body's screen is open.
    loot: LootState,
    /// The magazine being loaded from an ammo box, if one is.
    loading: Option<Loading>,
    /// What a restart rebuilds the characters from, in the same world.
    origin: (Spawns, SimConfig),
    /// The body the player holds the rifle with, if the sim was given one.
    held_body: Option<PlayerBody>,
    /// The ladder the player is on, if any. Simulation state: the running move (ADR-0051).
    ladder: Option<OnLadder>,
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
            ladders: Vec::new(),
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

    #[expect(clippy::too_many_lines, reason = "existing debt")]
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
                walk: config.walk_speed,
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
            carry: RifleCarry::default(),
            carry_tuning: config.rifle_carry,
            held_ease: HeldPoseEase::new(HeldPose::SHOULDERED),
            hand_work: crate::fp_body::LeftHandWork::default(),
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
            ladder: None,
        };
        // Full against the pool the start kit resolves to, not the bare baseline.
        sim.stamina = Stamina::full(sim.stat(Stat::Stamina));
        sim
    }

    /// The physics world, read-only, for a camera that probes it.
    pub fn world(&self) -> &PhysicsWorld {
        &self.world
    }

    /// Runs one tick of `dt` seconds.
    ///
    /// While the player is dead only `command.restart` is read, and it puts every character
    /// back at its spawn, as a fresh sim over the same world would have them. A dead player's
    /// climb ends, and while the body is off the ground it still falls: the tick moves it with
    /// no command and steps the world. Otherwise the
    /// player body's clips advance, the enemies perceive and move, the player's stamina steps and
    /// the player moves (at sprint speed while sprinting, at the walk speed with any backward
    /// part or `command.walk`, slower while a lean is held), the world
    /// steps, the player body takes the clip and pitch of the moved
    /// player, the player's lean blends within the room beside it, the player's rounds in flight
    /// step, the player's weapon actions apply (a pull sends a round that first steps next tick,
    /// or under `command.simple` hits at once), then the enemies that decided to fire do, and
    /// enemies that died leave the world.
    pub fn tick(&mut self, command: &SearchlightCommand, dt: f32) {
        self.traces.clear();
        // Walk masks sprint once, before anything reads it, so a sprint held while walking
        // is no press, stands no crouched player and drains nothing.
        let command = &SearchlightCommand {
            sprint: command.sprint && !command.walk,
            ..*command
        };
        if self.player_body.is_dead() {
            self.loot = LootState::Idle;
            self.stop_loading();
            self.stance_input
                .hold_keys(command.sprint, command.movement.jump);
            self.ladder = None;
            if command.restart {
                self.restart();
            } else if !self.player().grounded {
                // The body still falls: the normal settings, and nothing pressed.
                self.world
                    .move_character(
                        self.player,
                        &moho_physics::CharacterCommand::default(),
                        &self.move_settings,
                        dt,
                    )
                    .expect("the sim never removes the player");
                self.world.step(dt);
            }
            return;
        }
        self.advance_player_body(dt);
        self.advance_enemy_bodies(dt);
        let firing = self.move_enemies(dt);
        let began_on_a_ladder = self.ladder.is_some();
        let sprinting = self.move_player(command, dt);
        let command = &if began_on_a_ladder {
            ladder::without_the_keys_of_a_climb(command)
        } else {
            *command
        };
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
            self.interrupt_reload();
        }
        let carried = self.carry.step(
            &CarryInput {
                request: command.low_ready,
                fire_pressed: command.fire,
                fire_held: command.fire_held,
                aiming: command.aiming,
                sprinting,
            },
            &self.carry_tuning,
        );
        self.advance_weapon();
        // After the weapon advances, so the draw takes its full time from the tick of leaving.
        if began_on_a_ladder && self.ladder.is_none() && self.is_away() {
            self.take_out();
        }
        // After the step, so a sprint that starts on the look tick keeps the reading that step
        // made. A sprint before the look cuts the check with no reading.
        if sprinting {
            self.cancel_check();
        }
        if let Some(slot) = command.switch {
            self.switch_weapon(slot);
        }
        // Every new press re-arms the dry click, even one the carry holds back.
        if command.fire {
            self.dry_clicked = false;
        }
        let automatic_repeat = command.fire_held
            && matches!(
                self.weapon,
                Weapon::Ready | Weapon::Reloading { .. } | Weapon::Checking(_)
            )
            && self.handling().fire == FireBehaviour::FullAuto;
        if carried.may_fire && (command.fire || carried.release_pull || automatic_repeat) {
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
        self.step_held_pose();

        self.fire_enemies(&firing, command.god_mode);
        self.remove_dead_enemies();
        if self.player_body.is_dead() {
            // Death ends looting on the tick it happens: no queued move applies.
            self.loot = LootState::Idle;
            self.stop_loading();
            self.outbox.push(Feedback::PlayerDied);
        } else {
            self.step_looting(command);
        }
    }

    /// The player's move for the tick: a ladder's if the player began it on one, otherwise the
    /// stance command's, at the gait it asks for. Returns whether the player sprints.
    fn move_player(&mut self, command: &SearchlightCommand, dt: f32) -> bool {
        if self.ladder.is_some() {
            self.move_on_ladder(command, dt);
            return false;
        }
        self.leaning_held = command.lean.is_some();
        let mut movement = self.stance_input.command(command, self.is_standing());
        let before = self.player();
        movement.yaw_delta = self.capped_turn(movement.yaw_delta, dt);
        let sheet = self.carry_sheet();
        let pool = sheet.stat(Stat::Stamina);
        let sprinting = self.sprint_permitted(command.sprint, &movement, pool);
        let gait = self.gait_speeds.speed(Gait::of(
            movement.forward,
            movement.right,
            sprinting,
            command.walk,
        ));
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
        sprinting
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

    /// How the rifle is carried after the last tick.
    #[must_use]
    pub fn carry_pose(&self) -> CarryPose {
        self.carry.pose(self.sprinting)
    }

    /// The carry the player picked after the last tick; a sprint lowers the pose without
    /// changing it.
    #[must_use]
    pub fn chosen_carry(&self) -> Chosen {
        self.carry.chosen()
    }

    /// Where the player's rifle sits relative to the view after the last tick.
    #[must_use]
    pub fn held_pose(&self) -> HeldPose {
        self.held_ease.pose()
    }

    /// How far the player's rifle is raised after the last tick: 1 shouldered, 0 lowered, eased
    /// with [`Self::held_pose`].
    #[must_use]
    pub fn held_raised(&self) -> f32 {
        self.held_ease.raised()
    }

    /// The work the player's left hand does after the last tick, and the work it last let go of.
    #[must_use]
    pub fn hand_work(&self) -> crate::fp_body::LeftHandWork {
        self.hand_work
    }

    /// The work the left hand does after this tick, and the work it let go of: a work that ended,
    /// changed stage or began again is let go of as it ran the tick before, for the
    /// [`crate::fp_body::LET_GO_TICKS`] the hand eases over.
    fn step_hand_work(&mut self) {
        use crate::fp_body::HandWork;
        let now = self
            .reload_view()
            .map(HandWork::Reload)
            .or_else(|| self.check_view().map(HandWork::Check));
        let before = self.hand_work.now;
        let continues = match (before, now) {
            (Some(HandWork::Reload(a)), Some(HandWork::Reload(b))) => {
                a.stage == b.stage && b.elapsed >= a.elapsed
            }
            (Some(HandWork::Check(a)), Some(HandWork::Check(b))) => b.elapsed >= a.elapsed,
            (None, _) => true,
            _ => false,
        };
        let mut let_go = self.hand_work.let_go;
        if let Some((work, since)) = let_go {
            let_go = (since < crate::fp_body::LET_GO_TICKS).then_some((work, since + 1));
        }
        if !continues && let Some(work) = before {
            let_go = Some((work, 0));
        }
        self.hand_work = crate::fp_body::LeftHandWork { now, let_go };
    }

    /// Moves the rifle's pose on by a tick, then aims it at where the carry and the weapon now
    /// want it. The goals, first to last: the work pose of the running stage or check, raised over
    /// the raise ticks (the charge's own pose from its first tick; from 0.75 of the charge or the
    /// check, shouldered over [`WORK_RETURN_TICKS`] when the carry is up, and the low-ready pose
    /// for the drawn posture over [`WORK_LOWER_TICKS`] when it is down); the
    /// sprint pose while sprinting with the carry down; the low-ready pose for the drawn posture
    /// with the carry down; shouldered. A change to or from the sprint pose takes the lowering
    /// ticks, since the carry stays down; only a change between two low-ready poses takes the
    /// posture change's ticks. The tick after work ran, shouldered takes [`WORK_RETURN_TICKS`] and
    /// a lowered pose [`WORK_LOWER_TICKS`]. After the weapon acts, so an action begun on this tick
    /// raises the rifle on it.
    fn step_held_pose(&mut self) {
        use crate::fp_body::HandWork;
        self.held_ease.step();
        let worked_before = self.hand_work.now.is_some();
        self.step_hand_work();
        let timed = matches!(self.weapon, Weapon::Reloading { .. } | Weapon::Checking(_));
        let lowered = matches!(self.carry.phase(), Phase::Lowering { .. } | Phase::Down);
        let raise_ticks = self.carry_tuning.raise_ticks;
        if let Some(work) = self.hand_work.now {
            let (pose, returns) = match work {
                HandWork::Reload(view) => (
                    if view.stage == Stage::Charge {
                        charge_pose_for(self.drawn_posture())
                    } else {
                        SHIPPED_WORK_POSE
                    },
                    view.stage == Stage::Charge && view.elapsed * 4 >= view.ticks * 3,
                ),
                HandWork::Check(view) => (SHIPPED_WORK_POSE, view.elapsed * 4 >= view.ticks * 3),
            };
            if returns && lowered {
                self.held_ease
                    .aim(low_ready_for(self.drawn_posture()), WORK_LOWER_TICKS);
            } else if returns {
                self.held_ease.aim(HeldPose::SHOULDERED, WORK_RETURN_TICKS);
            } else {
                self.held_ease.aim_raised(pose, raise_ticks);
            }
        } else if lowered && !timed {
            let goal = if self.sprinting {
                SHIPPED_SPRINT_POSE
            } else {
                low_ready_for(self.drawn_posture())
            };
            let held = self.held_ease.goal();
            let is_low_ready = |pose: HeldPose| {
                [Posture::Standing, Posture::Prone]
                    .map(low_ready_for)
                    .contains(&pose)
            };
            let ticks = if worked_before {
                WORK_LOWER_TICKS
            } else if is_low_ready(held) && is_low_ready(goal) && held != goal {
                u32::from(self.move_settings.prone_ticks)
            } else {
                self.carry_tuning.lower_ticks
            };
            self.held_ease.aim(goal, ticks);
        } else {
            let ticks = if worked_before {
                WORK_RETURN_TICKS
            } else {
                raise_ticks
            };
            self.held_ease.aim(HeldPose::SHOULDERED, ticks);
        }
    }

    /// The player's state after the last tick.
    pub fn player(&self) -> CharacterState {
        self.world
            .character(self.player)
            .expect("the sim never removes the player")
    }

    /// The simulation's tuning, as it was built.
    fn config(&self) -> &SimConfig {
        &self.origin.1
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

    /// The body of dummy `target`, or `None` if there is no such dummy.
    pub fn dummy_body(&self, target: u16) -> Option<&Body> {
        self.targets[..self.dummy_count]
            .get(usize::from(target))
            .map(|dummy| &dummy.body)
    }

    /// The hull and eye the player and every target were built with.
    pub fn character_body(&self) -> &CharacterBody {
        &self.body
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
mod tests;

#[cfg(test)]
mod carry_tests;

#[cfg(test)]
mod adversarial_tests;

#[cfg(test)]
mod enemy_tests;

#[cfg(test)]
mod pinned_behaviour_tests;

#[cfg(test)]
mod god_mode_tests;

#[cfg(test)]
mod grade_tests;

#[cfg(test)]
mod group_tests;

#[cfg(test)]
mod leader_lift_tests;

#[cfg(test)]
mod enemy_body_tests;

#[cfg(test)]
mod feet_tests;

#[cfg(test)]
mod walk_tests;

#[cfg(test)]
mod ladder_tests;

#[cfg(test)]
mod ladder_challenge_tests;

#[cfg(test)]
mod ladder_weapon_tests;

#[cfg(test)]
mod load_follow_tests;

#[cfg(test)]
mod open_body_tests;

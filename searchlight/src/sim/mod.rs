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
use crate::input::SearchlightCommand;
use crate::round::RoundInFlight;
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;

mod body;
mod enemies;
mod enemy_bodies;
mod hit_volumes;
mod inventory;
mod loot;
mod movement;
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
use self::loot::LootState;
pub use self::loot::{DeadBody, SearchProgress, USE_REACH, UseTarget};
pub use self::rounds::RoundTrace;
#[cfg(test)]
use self::rounds::next_signed;
use self::rounds::{PLAYER_SPREAD_STREAM, SPREAD_STREAM};
pub(crate) use self::spawn::dummy_at;
#[cfg(test)]
use self::spawn::nearest_waypoint;
use self::spawn::{GROUP_STREAM, Spawns, target_number};
pub use self::spawn::{SpawnError, Start};
pub use self::stance::STAND_HEIGHT;
#[cfg(test)]
use self::stance::engine_stance;
pub(crate) use self::stance::standing_floor;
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

    /// The physics world, read-only, for a camera that probes it.
    pub fn world(&self) -> &PhysicsWorld {
        &self.world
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
            self.interrupt_reload();
        }
        self.advance_weapon();
        if let Some(slot) = command.switch {
            self.switch_weapon(slot);
        }
        if command.fire {
            self.dry_clicked = false;
            self.pull_trigger(command.simple);
        } else if command.fire_held
            && matches!(self.weapon, Weapon::Ready | Weapon::Reloading { .. })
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
            self.outbox
                .push(Feedback::MagazineCheck(self.magazine_reading()));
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
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use moho_physics::CharacterCommand;

    use super::test_fixtures::*;
    use super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{
        DT, arena_on, arena_with, arena_with_controls, flat_floor, mag, rifle_from, room,
        run_until_hit, run_until_settled, set_round_damage, test_config, world_with,
    };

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

    /// Like [`control_sim`] with a dummy standing on `dummy`.
    fn control_sim_with_dummy(controls: &[(Vec3, Vec3)], dummy: Vec3) -> SearchlightSim {
        let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], controls);
        let arena = Arc::new(Arena {
            dummy_spawns: vec![dummy],
            ..(*arena).clone()
        });
        SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
    }

    /// A post just behind the player at the origin.
    fn post_behind() -> (Vec3, Vec3) {
        (Vec3::new(-0.3, 0.0, -1.4), Vec3::new(0.3, 2.0, -1.0))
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

    use crate::test_support::{carrying, weighing};

    /// How far `sim`'s player gets over the next 60 ticks of walking forward.
    fn walked(sim: &mut SearchlightSim) -> f32 {
        let start = sim.player().position;
        hold(sim, &walking(None), 60);
        let end = sim.player().position;
        Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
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

    fn slotting_inventory_item(index: usize) -> SearchlightCommand {
        asking(InventoryCommand::Move {
            from: Source::Inventory(index),
            to: Place::MagazineSlots,
        })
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

    use crate::test_support::{ammo_box, with_round_defs};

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
    fn pull_reload_and_check_in_one_tick_report_in_order_and_start_the_reload() {
        let mut reference = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(10), vec![mag(30, 30)]),
        );
        reference.tick(&pull(), DT);
        reference.drain_feedback();
        reference.tick(
            &SearchlightCommand {
                check: true,
                ..idle()
            },
            DT,
        );
        let Some(Feedback::MagazineCheck(before)) = reference.drain_feedback().pop() else {
            panic!("the reference check reported no level");
        };
        assert_ne!(
            before.band(),
            Some(MagazineLevel::Full),
            "the test needs a non-full pre-reload magazine"
        );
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

        assert_eq!(ticks[0], [Feedback::Fired, Feedback::MagazineCheck(before)]);
        assert!(ticks[1..10].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    }

    #[test]
    fn an_instant_reload_completes_before_the_check_reads_the_level() {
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

        let ticks = run(&mut sim, &[all]);

        assert_eq!(
            ticks[0],
            vec![
                Feedback::Fired,
                Feedback::ReloadDone,
                Feedback::MagazineCheck(MagazineReading::of(Some(&mag(30, 30)), true)),
            ]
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

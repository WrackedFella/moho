//! The fixed-tick simulation: player, rifle, dummies and the feedback they produce.
//! It holds no renderer, audio or UI handle.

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
mod weapon;

use std::collections::BTreeMap;
use std::sync::Arc;

#[cfg(test)]
use glam::Quat;
#[cfg(test)]
use glam::Vec2;
use glam::Vec3;
use moho_core::rng::{SimRng, StreamId};
#[cfg(test)]
use moho_core::sim_math::atan2;
use moho_level::NavMesh;
#[cfg(test)]
use moho_level::anim::{Animator, Playback};
#[cfg(test)]
use moho_physics::first_person_view;
use moho_physics::{
    CharacterBody, CharacterHandle, CharacterSpawn, CharacterState, HitVolume, MoveSettings,
    PhysicsWorld,
};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use self::body::PlayerBody;
use self::enemies::{Target, new_target, standing_or_crouching_only};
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
pub(crate) use self::spawn::dummy_at;
#[cfg(test)]
use self::spawn::nearest_waypoint;
use self::spawn::{GROUP_STREAM, Spawns, target_number};
pub use self::spawn::{SpawnError, Start};
#[cfg(test)]
use self::stance::engine_stance;
use self::stance::{StanceInput, posture};
use self::weapon::{Handling, Weapon};
use crate::arena::{Arena, FLIGHT_MARGIN, SETTLE_DT};
#[cfg(test)]
use crate::brain::Brain;
use crate::brain::EnemyTuning;
#[cfg(test)]
use crate::brain::flat_distance;
use crate::input::SearchlightCommand;
use crate::round::RoundInFlight;
#[cfg(test)]
use crate::shot::{ShotRay, Strike, resolve_shot};
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;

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
    /// Ticks a tactical reload (round in the chamber) takes: pressed on tick `t`, the
    /// weapon can fire again on tick `t + reload_ticks`.
    pub reload_ticks: u32,
    /// Ticks added to `reload_ticks` when the chamber is empty at the press.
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
    Given {
        item: ItemId,
        count: std::num::NonZeroU32,
    },
}

/// The only player the sim has; the groups keep room for four.
const PLAYER_SLOT: PlayerSlot = PlayerSlot::FIRST;

/// The engine stream enemy aim error draws from; later draws add streams of their own.
const SPREAD_STREAM: StreamId = StreamId::named("searchlight.enemy_spread");

/// The engine stream the player's shot scatter draws from, apart from the enemies' so theirs
/// stay as they were.
const PLAYER_SPREAD_STREAM: StreamId = StreamId::named("searchlight.player_spread");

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
    reload_ticks: u32,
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
            enemy_model: None,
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
        let held_body = spawns.player_model.clone().map(PlayerBody::new);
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
            reload_ticks: config.reload_ticks,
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

        self.advance_weapon();
        if let Some(slot) = command.switch {
            self.switch_weapon(slot);
        }
        if command.fire {
            self.dry_clicked = false;
            self.pull_trigger(command.simple);
        } else if command.fire_held
            && self.weapon == Weapon::Ready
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
        assert_eq!(sim.rifle().magazine().rounds(), 0);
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
        assert_eq!(sim.rifle().magazine().rounds(), 27);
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
        rifle.reload(mag(30, 30)).expect("the test magazine fits");
        let mut sim = arena_sim(rifle, vec![]);

        let full = run(&mut sim, &[check()]);
        let after_shot = run(&mut sim, &[pull(), idle(), idle(), check()]);

        assert_eq!(
            full,
            [vec![Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 30)),
                true
            ))]]
        );
        assert_eq!(
            after_shot.last().expect("four ticks ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 29)),
                true
            ))]
        );
    }

    #[test]
    fn checking_an_empty_magazine_reports_empty_without_spending_anything() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(&mut sim, &[check()]);

        assert_eq!(
            ticks,
            [vec![Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 0)),
                true
            ))]]
        );
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn checking_a_magazine_fired_dry_reports_an_empty_chamber() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(&mut sim, &[pull(), idle(), check()]);

        assert!(!sim.rifle().is_chambered());
        assert_eq!(
            ticks.last().expect("three ticks ran"),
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
        config.reload_ticks = reload_ticks;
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
        let cases = [
            (rifle_with(10), 10, 30, mag(30, 9)),
            (rifle_with(0), 14, 29, mag(30, 0)),
        ];
        for (rifle, duration, rounds, ejected) in cases {
            let chambered = rifle.is_chambered();
            let mut sim = charging_sim(rifle, vec![mag(30, 30)], 10, 4);
            let mut script = vec![reload()];
            script.extend(std::iter::repeat_n(pull(), duration - 1));
            script.push(idle());

            let ticks = run(&mut sim, &script);

            assert!(
                fired_on(&ticks).is_empty(),
                "chambered {chambered}: fired during the reload"
            );
            assert!(
                ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
                "chambered {chambered}: dry feedback during the reload"
            );
            assert_eq!(
                ticks[duration],
                [Feedback::ReloadDone],
                "chambered {chambered}"
            );
            assert_eq!(
                sim.rifle().magazine().rounds(),
                rounds,
                "chambered {chambered}"
            );
            assert_eq!(sim.rig().slots(), [None], "chambered {chambered}");
            assert_eq!(
                sim.loadout().inventory(),
                [Item::Magazine(ejected)],
                "chambered {chambered}"
            );
            assert!(sim.rifle().is_chambered());
        }
    }

    #[test]
    fn a_tactical_reload_ends_on_exactly_the_reload_tick() {
        let mut early = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);

        let before = run(&mut early, &reload_wait_pull(8));
        let after = run(&mut on_time, &reload_wait_pull(9));

        assert!(fired_on(&before).is_empty());
        assert_eq!(before[8], []);
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(sim_rounds(&on_time), (true, 29));
    }

    fn sim_rounds(sim: &SearchlightSim) -> (bool, u32) {
        (sim.rifle().is_chambered(), sim.rifle().magazine().rounds())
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

        assert!(fired_on(&before).is_empty());
        assert_eq!(before[8], []);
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

        assert!(fired_on(&before).is_empty());
        assert_eq!(before[8], []);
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
                config.reload_ticks = 10;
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
        let held_mid_reload = (sim.rifle().magazine().clone(), sim.rig().slots().to_vec());
        let rest = run(&mut sim, &[idle(); 6]);

        assert!(mid.iter().all(Vec::is_empty), "{mid:?}");
        assert_eq!(held_mid_reload.0, mag(30, 0));
        assert_eq!(held_mid_reload.1, [Some(mag(30, 30))]);
        assert!(rest[..5].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[5], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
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

        fn config() -> SimConfig {
            test_config(rifle_from(mag(30, 30)), vec![])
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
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
            &mag(30, 8),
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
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
            assert_eq!(sim.rifle().magazine(), &mag(30, 30), "{from}");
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
        let sim = arena_sim(rifle_with(5), vec![]).with_player_body(Arc::clone(&model));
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
        let (mut sim, model) = held_sim();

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

        let loaded = sim.rifle().magazine().rounds();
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

        let loaded = sim.rifle().magazine().rounds();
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
        (config.reload_ticks, config.charge_ticks) = times;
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
            sim.rifle().magazine().clone(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &script[1..]);

        assert_eq!(started, [vec![]]);
        assert_eq!(held.0, Some(mag(30, 30)), "the magazine is in hand");
        assert_eq!(held.1, mag(30, 9), "the rifle keeps its own until the end");
        assert_eq!(held.2, [rag()]);
        assert!(rest[..9].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[9], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [rag(), Item::Magazine(mag(30, 9))]
        );
    }

    #[test]
    fn the_rifle_cannot_fire_during_a_hand_reload() {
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

        assert!(fired_on(&ticks).is_empty(), "{ticks:?}");
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "{ticks:?}"
        );
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 20), "the key reload's");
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30), "the hand reload's");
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 8));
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
            let mut config = test_config(rifle_with(10), vec![]);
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
            assert_eq!(sim.rifle().magazine(), &mag(30, 0), "chambered {chambered}");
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
            assert_eq!(sim.rifle().magazine(), &mag(30, 30), "{from}");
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
        let mut eyes = vec![sim.player_eye().y];

        sim.tick(&crouch_press(), DT);
        eyes.push(sim.player_eye().y);
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(sim.player_eye().y);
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
            (sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye rests at crouched height, got {}",
            sim.player_eye().y
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }

    #[test]
    fn a_second_crouch_press_stands_the_player_up() {
        let mut sim = crouched_on(flat_floor());
        let mut eyes = vec![sim.player_eye().y];

        sim.tick(&crouch_press(), DT);
        eyes.push(sim.player_eye().y);
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(sim.player_eye().y);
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
        let lowest = sim.player_eye().y;
        let mut eyes = Vec::new();

        sim.tick(&crouch_press(), DT);
        eyes.push(sim.player_eye().y);
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(sim.player_eye().y);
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
            (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the player is standing again, got {}",
            sim.player_eye().y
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
            (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
            "after the crouch time the eye is at standing height, got {}",
            sim.player_eye().y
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

    #[test]
    fn prone_from_standing_crouches_first_then_lies_down() {
        let mut sim = settled_for_prone_on(flat_floor());
        let mut states = Vec::new();
        let mut eyes = vec![sim.player_eye().y];

        sim.tick(&prone_press(), DT);
        states.push(sim.player());
        eyes.push(sim.player_eye().y);
        for _ in 1..(CROUCH_TICKS + PRONE_TICKS) {
            sim.tick(&idle(), DT);
            states.push(sim.player());
            eyes.push(sim.player_eye().y);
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
        let feet = state.position.y - sim.hull_centre_height(state.stance);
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
        let rounds = sim.rifle().magazine().rounds();
        let mut feedback = Vec::new();

        for _ in 0..30 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the rising leg had ended");
        assert_eq!(sim.rifle().magazine().rounds(), rounds);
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
                let rounds = sim.rifle().magazine().rounds();

                sim.tick(&command, DT);

                let state = sim.player();
                if settled_at.is_none() && (state.from, state.stance) == (target, target) {
                    settled_at = Some(tick);
                }
                if first_shot.is_none() && sim.rifle().magazine().rounds() < rounds {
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
                let rounds = sim.rifle().magazine().rounds();

                sim.tick(&command, DT);

                let after = sim.player();
                sim.drain_feedback();
                LegTick {
                    settled_before: before.from == before.stance,
                    settled_after: after.from == after.stance,
                    turn: turned_by(before.yaw, after.yaw),
                    fired: sim.rifle().magazine().rounds() < rounds,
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
        let rounds = sim.rifle().magazine().rounds();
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
        assert_eq!(sim.rifle().magazine().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn firing_during_the_crouch_leg_spends_no_round() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.drain_feedback();
        let rounds = sim.rifle().magazine().rounds();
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
        assert_eq!(sim.rifle().magazine().rounds(), rounds);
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
        let rounds = sim.rifle().magazine().rounds();

        sim.tick(&fire_command(), DT);

        assert_eq!(sim.drain_feedback(), [Feedback::Fired]);
        assert_eq!(sim.rifle().magazine().rounds(), rounds - 1);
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
        let eye_after_one = sim.player_eye().y;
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
        assert!((sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE);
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
        assert!((sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE);
        assert_eq!(
            struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the restarted player's head is not at standing height"
        );
    }

    #[test]
    fn a_lying_hull_is_centred_at_its_radius_and_an_upright_one_at_half_its_length() {
        let mut config = crouching_config();
        let lying = moho_physics::Stature {
            hull: moho_physics::Hull {
                shape: moho_physics::HullShape::Capsule,
                radius: 0.3,
                length: 1.6,
            },
            eye_height: 0.3,
        };
        config.character_body.prone = Some(lying);
        let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let crouched = sim
            .body
            .crouched
            .expect("the shipped body crouches")
            .hull
            .length;

        assert_eq!(sim.hull_centre_height(moho_physics::Stance::Prone), 0.3);
        assert_eq!(
            sim.hull_centre_height(moho_physics::Stance::Crouch),
            crouched / 2.0
        );
        assert_eq!(
            sim.hull_centre_height(moho_physics::Stance::Stand),
            sim.body.standing.hull.length / 2.0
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
            reload_ticks,
            charge_ticks,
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
        let mut sim = armed_sim(smg_in_hand(5, FireBehaviour::FullAuto, vec![spare]));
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
        assert_eq!(rifle.magazine().item(), &ItemId::new("half_mag"));
        assert_eq!(rifle.magazine().rounds(), 14);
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
                sim.loadout()
                    .weapon(WeaponSlot::Primary)
                    .map(|rifle| rifle.magazine().item().clone()),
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
                .map(|pistol| pistol.magazine().item().clone()),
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
            let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
    }

    #[test]
    fn an_instant_reload_completes_before_the_check_reads_the_level() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.reload_ticks = 0;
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
        assert_eq!(sim.rifle().magazine(), &mag(30, 30));
        assert_eq!(sim.rig().magazines().count(), 1);
        assert_eq!(sim.rig().free_slots(), 1);
        assert_eq!(
            sim.loadout().inventory(),
            [searchlight_rules::Item::Magazine(mag(30, 9))],
            "one reload ran: the ejected magazine is in the inventory once"
        );
    }
}

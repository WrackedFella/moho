//! Where characters start: the spawn markers, the formation a group stands in and the spawns the
//! sim adds after it was built.

use std::sync::Arc;

use glam::{Vec2, Vec3};
use moho_core::rng::StreamId;
use moho_core::sim_math::atan2;
use moho_level::NavMesh;
use moho_physics::{CharacterBody, CharacterEffect, PhysicsWorld};
use searchlight_rules::prelude::*;

use super::enemies::new_target;
use super::enemy_bodies::enemy_animator_for;
use super::stance::standing_centre;
use super::{PLAYER_SLOT, SearchlightSim, SimConfig};
use crate::arena::{Arena, SETTLE_DT};
use crate::brain::flat_distance;
use crate::cover;
use crate::ladder::Ladder;

/// The target number of the dummy at `index` in a spawn list.
///
/// # Panics
/// If `index` is more than a `u16` target number can name.
pub(super) fn target_number(index: usize) -> u16 {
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
pub(super) fn nearest_waypoint(spawn: Vec3, route: &[Vec3]) -> (usize, f32) {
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
pub(super) fn path_reaches(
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

/// The engine stream the groups' wake delays draw from, apart from every aim stream.
pub(super) const GROUP_STREAM: StreamId = StreamId::named("searchlight.group_tactics");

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

/// Where a sim's characters start.
#[derive(Clone, Debug)]
pub(super) struct Spawns {
    pub(super) player: Vec3,
    pub(super) dummies: Vec<Vec3>,
    /// Enemies standing from the start, a prefix of the targets after the dummies.
    pub(super) enemies: Vec<Vec3>,
    /// Every enemy spawn marker the arena has, whether or not an enemy starts on it.
    pub(super) markers: Vec<Vec3>,
    pub(super) route: Vec<Vec3>,
    pub(super) covers: Vec<Vec3>,
    /// The ladders the player can climb, so a restart keeps them.
    pub(super) ladders: Vec<Ladder>,
    pub(super) nav: Arc<NavMesh>,
    pub(super) bounds: FlightBounds,
    /// The body the player holds the rifle with, which starts its idle clip on every assemble.
    pub(super) player_model: Option<Arc<moho_level::Model>>,
    /// The stride speeds of the player body's gait clips, kept so a restart need not measure them.
    pub(super) player_gaits: Option<Gaits>,
    /// The body every enemy is drawn as, whose idle clip starts on every spawn.
    pub(super) enemy_model: Option<Arc<moho_level::Model>>,
    /// The stride speeds of the enemy body's gait clips.
    pub(super) enemy_gaits: Option<Gaits>,
}

impl SearchlightSim {
    /// Merges what reached the groups during the last tick, drawing wake delays from the group
    /// stream, and logs each group that has just begun to wake.
    pub(super) fn merge_groups(&mut self) {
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
            ladders: arena.ladders.clone(),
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

    /// Queues the player's return to the floor point `feet` facing `yaw` and `pitch`, applied at
    /// the start of the next tick's step.
    /// A climb in progress ends.
    pub fn return_player_to(&mut self, feet: Vec3, yaw: f32, pitch: f32) {
        self.ladder = None;
        if self.is_away() {
            self.take_out();
        }
        let centre = feet + Vec3::Y * self.body.centre_above_feet(self.player().stance);
        for effect in [
            CharacterEffect::Teleport {
                position: centre,
                keep_velocity: false,
            },
            CharacterEffect::SetLook { yaw, pitch },
        ] {
            self.world
                .queue_effect(self.player, effect)
                .expect("the sim never removes the player");
        }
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
}

#[cfg(test)]
mod tests {
    use moho_physics::Stance;

    use super::super::test_fixtures::prone_on;
    use super::super::test_fixtures::{
        CROUCH_TICKS, PRONE_TICKS, SETTLE_TICKS, crouch_press, hold, idle, prone_config, rifle_with,
    };
    use super::*;
    use crate::input::SearchlightCommand;
    use crate::sim::feet_of;
    use crate::test_support::{DT, flat_floor, test_config};

    /// How far from a wanted place or look a settled value may be.
    const TOLERANCE: f32 = 5e-4;

    fn settled() -> SearchlightSim {
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim
    }

    fn feet_height(sim: &SearchlightSim) -> f32 {
        feet_of(&sim.body, &sim.player()).y
    }

    #[test]
    fn return_player_to_sets_the_place_and_look_on_the_next_tick() {
        let mut sim = settled();
        let before = sim.player();
        let feet = Vec3::new(5.0, 0.0, -3.0);

        sim.return_player_to(feet, 1.0, 0.3);
        let queued = sim.player();
        sim.tick(&idle(), DT);

        let after = sim.player();
        let wanted = feet + Vec3::Y * sim.body.centre_above_feet(Stance::Stand);
        assert_eq!(
            queued.position, before.position,
            "nothing moves before the tick"
        );
        assert!(
            after.position.abs_diff_eq(wanted, TOLERANCE),
            "the player is at {:?}, wanted {wanted:?}",
            after.position
        );
        assert!((after.yaw - 1.0).abs() < TOLERANCE, "yaw {}", after.yaw);
        assert!(
            (after.pitch - 0.3).abs() < TOLERANCE,
            "pitch {}",
            after.pitch
        );
    }

    #[test]
    fn return_player_to_stops_a_moving_player() {
        let mut sim = settled();
        let walk = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &walk, 20);
        assert!(sim.player().velocity.length() > 0.5, "the player is moving");

        sim.return_player_to(Vec3::new(-4.0, 0.0, 6.0), 0.0, 0.0);
        sim.tick(&idle(), DT);

        let speed = sim.player().velocity.length();
        assert!(
            speed < 0.1,
            "the returned player still moves at {speed} m/s"
        );
    }

    #[test]
    fn a_place_saved_standing_returns_a_crouched_or_prone_player_with_feet_on_the_floor() {
        let mut crouched = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], prone_config());
        hold(&mut crouched, &idle(), SETTLE_TICKS);
        crouched.tick(&crouch_press(), DT);
        hold(
            &mut crouched,
            &idle(),
            CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS,
        );
        let prone = prone_on(flat_floor());

        for (wanted, mut sim) in [(Stance::Crouch, crouched), (Stance::Prone, prone)] {
            assert_eq!(sim.player().stance, wanted, "the player never came to rest");
            sim.return_player_to(Vec3::new(4.0, 0.0, -2.0), 0.0, 0.0);
            sim.tick(&idle(), DT);

            let height = feet_height(&sim);
            assert!(
                height.abs() < TOLERANCE,
                "{wanted:?}: the feet are {height} m off the floor on the first tick after"
            );
            assert_eq!(
                sim.player().stance,
                wanted,
                "return leaves the stance alone"
            );
        }
    }

    #[test]
    fn a_place_saved_crouched_returns_a_standing_player_with_feet_on_the_floor() {
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        assert_eq!(sim.player().stance, Stance::Crouch);
        let saved = feet_of(&sim.body, &sim.player()) + Vec3::new(4.0, 0.0, -2.0);
        let stand = SearchlightCommand {
            sprint: true,
            ..SearchlightCommand::default()
        };
        sim.tick(&stand, DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        assert_eq!(sim.player().stance, Stance::Stand);

        sim.return_player_to(saved, 0.0, 0.0);
        sim.tick(&idle(), DT);

        let height = feet_height(&sim);
        assert!(
            height.abs() < TOLERANCE,
            "the feet are {height} m off the floor on the first tick after"
        );
        let player = sim.player();
        assert!(
            (player.position.x - saved.x).abs() < TOLERANCE
                && (player.position.z - saved.z).abs() < TOLERANCE,
            "the player is at {:?}, wanted x and z of {saved:?}",
            player.position
        );
    }
}

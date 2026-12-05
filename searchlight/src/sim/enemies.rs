//! The enemies and dummies: their state, perception and movement, firing, deaths and lifts.

#[cfg(test)]
mod enemy_tests;
#[cfg(test)]
mod god_mode_tests;
#[cfg(test)]
mod grade_tests;
#[cfg(test)]
mod leader_lift_tests;

use glam::Vec3;
use moho_level::anim::Animator;
use moho_physics::{
    CharacterBody, CharacterCommand, CharacterHandle, CharacterSpawn, CharacterState, PhysicsWorld,
};
use searchlight_rules::prelude::*;

use super::enemy_bodies::dying_animator;
use super::hit_volumes::body_volumes;
use super::rounds::{aim_basis, heard_shot, next_signed};
use super::spawn::{nearest_waypoint, path_reaches, target_number};
use super::{DeadBody, Feedback, PLAYER_SLOT, SearchlightSim, standing_centre, standing_floor};
use crate::brain::{Brain, Percept, notices};
use crate::cover::{self, Threat};
use crate::shot::{ShotRay, Strike, resolve_shot};
use crate::tag::SurfaceTag;

/// A dummy or an enemy: a character with hit volumes and a body. Enemies also think.
#[derive(Debug)]
pub(super) struct Target {
    /// `None` once an enemy died and left the world.
    pub(super) handle: Option<CharacterHandle>,
    pub(super) body: Body,
    /// `None` for a dummy.
    pub(super) enemy: Option<Enemy>,
    /// Where the player stood when it put this enemy under fire, by a non-lethal hit or a near
    /// miss that reached the grade's count; read by the next percept step.
    pub(super) under_fire: Option<Vec3>,
    /// Near misses taken since the last time this enemy was put under fire.
    pub(super) near_misses: u32,
    /// The clip playback of a living enemy in a sim with an enemy body. Simulation state
    /// (ADR-0039); never a pose.
    pub(super) animator: Option<Animator>,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Enemy {
    pub(super) brain: Brain,
    pub(super) grade: Grade,
    /// The grade it fights as this tick: `grade` lifted by `lift`.
    pub(super) effective: Grade,
    /// The grade of its living leader when that leader is near and in its sight this tick.
    pub(super) lift: Option<Grade>,
    /// The group it belongs to, a place in the sim's `Groups`.
    pub(super) group: GroupId,
}

/// `body` as a target has it: targets are never asked to lie down, so they have no prone stature.
pub(super) fn standing_or_crouching_only(body: CharacterBody) -> CharacterBody {
    CharacterBody {
        prone: None,
        ..body
    }
}

/// A target standing on the floor point `spawn` as target number `index`. With a route and a
/// grade it is an enemy of that grade, facing the nearest waypoint; without, a dummy.
pub(super) fn new_target(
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

impl SearchlightSim {
    /// Lets every living enemy look for the player, think and move; returns the indices of
    /// those that want to fire.
    pub(super) fn move_enemies(&mut self, dt: f32) -> Vec<usize> {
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

    /// Fires the enemies in `firing`, in order, skipping any that died this tick and all of
    /// them once the player is dead.
    pub(super) fn fire_enemies(&mut self, firing: &[usize], god_mode: bool) {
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
    pub(super) fn with_spread(&mut self, direction: Vec3, aim_error: f32) -> Vec3 {
        let forward = direction.normalize_or_zero();
        let (right, up) = aim_basis(forward);
        let across = next_signed(&mut self.rng) * aim_error;
        let rise = next_signed(&mut self.rng) * aim_error;
        forward + right * across + up * rise
    }

    /// Takes enemies whose body died out of the world, so shots pass through.
    pub(super) fn remove_dead_enemies(&mut self) {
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
}

//! The player's shots: scatter, rounds in flight, near misses and the hits they land.

use glam::Vec3;
use moho_core::rng::{SimRng, StreamId};
use searchlight_rules::prelude::*;

use super::spawn::target_number;
use super::{Feedback, Handling, PLAYER_SLOT, SearchlightSim};
use crate::round::{RoundInFlight, step_round};
use crate::shot::{Strike, passes_within};
use crate::tag::SurfaceTag;

/// The engine stream enemy aim error draws from; later draws add streams of their own.
pub(super) const SPREAD_STREAM: StreamId = StreamId::named("searchlight.enemy_spread");

/// The engine stream the player's shot scatter draws from, apart from the enemies' so theirs
/// stay as they were.
pub(super) const PLAYER_SPREAD_STREAM: StreamId = StreamId::named("searchlight.player_spread");

/// A gunshot fired from `origin`, which any group in earshot may hear.
pub(super) fn heard_shot(origin: Vec3) -> GroupEvent {
    GroupEvent {
        member: None,
        slot: PLAYER_SLOT,
        position: origin,
        source: KnownSource::Heard,
    }
}

/// The right and up axes across `forward` that an aim error turns a shot along; looking straight
/// up or down, where right is undefined, takes +X.
pub(super) fn aim_basis(forward: Vec3) -> (Vec3, Vec3) {
    let right = forward.cross(Vec3::Y).normalize_or(Vec3::X);
    (right, right.cross(forward))
}

/// The next draw of `rng`, uniform in `[-1, 1)`.
pub(super) fn next_signed(rng: &mut SimRng) -> f32 {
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

impl SearchlightSim {
    /// Puts a round in the air at `origin` along `direction`, fired from `from`.
    pub(super) fn fly_round(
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
    pub(super) fn scattered(&mut self, forward: Vec3) -> Vec3 {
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
    pub(super) fn hitscan(&mut self, origin: Vec3, direction: Vec3, from: Vec3, damage: u32) {
        let strike = self.shot_along(origin, direction, self.bounds.reach());
        let end = strike.map_or(origin + direction * self.bounds.reach(), |strike| {
            strike.point
        });
        self.land_player_shot(origin, end, strike, from, damage, &mut Vec::new());
    }

    /// Steps every round in flight once, in the order they were fired, and drops those that
    /// ended.
    pub(super) fn step_rounds(&mut self, gravity: f32, dt: f32) {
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
    pub(super) fn apply_player_hit(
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
}

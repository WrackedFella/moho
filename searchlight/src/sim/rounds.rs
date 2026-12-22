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

#[cfg(test)]
mod tests {
    use moho_physics::CharacterCommand;

    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{
        DT, arena_on, arena_with, flat_floor, run_until_hit, run_until_settled, set_round_damage,
        test_config, world_with,
    };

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
            standard_apex > stand_height() + 1.0,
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
}

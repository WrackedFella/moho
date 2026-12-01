//! A round in the air: stepped through the rules' flight maths, with the cast that decides what
//! each step strikes.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::{ShotRay, Strike, resolve_shot};

/// A round flying: where it is, how it flies, and who fired it.
#[derive(Clone, Debug)]
pub struct RoundInFlight {
    /// Where the round is and how fast it moves.
    pub flight: Flight,
    /// How it slows.
    pub ballistics: Ballistics,
    /// Whose volumes never stop it.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// The enemies, by target number, this round has already counted a near miss for.
    pub near_missed: Vec<u16>,
}

/// One step of a round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The round after the step, as if nothing had stopped it.
    pub flight: Flight,
    /// Where the step ended: the strike point, or the new position.
    pub end: Vec3,
    /// What the step reached first, if anything.
    pub strike: Option<Strike>,
}

/// Steps `round` once under `gravity` for `dt` seconds and casts from where it was to where it
/// went.
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let flight = round.flight.step(&round.ballistics, gravity, dt);
    let segment = flight.position - round.flight.position;
    let range = segment.length();
    let strike = if range > 0.0 {
        resolve_shot(
            world,
            ShotRay {
                origin: round.flight.position,
                direction: segment,
                range,
                ignore: round.shooter,
            },
        )
    } else {
        None
    };
    RoundStep {
        flight,
        end: strike.map_or(flight.position, |strike| strike.point),
        strike,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::player_hit_volumes;
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, world_with};
    use searchlight_rules::STANDARD_GRAVITY;

    fn ballistics() -> Ballistics {
        Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        }
    }

    /// A round at `position` moving at 940 m/s along +Z, fired by nobody.
    fn round_at(position: Vec3) -> RoundInFlight {
        RoundInFlight {
            flight: Flight {
                position,
                velocity: Vec3::new(0.0, 0.0, 940.0),
            },
            ballistics: ballistics(),
            shooter: None,
            from: Vec3::ZERO,
            near_missed: Vec::new(),
        }
    }

    fn wall_at(z: f32) -> (Vec3, Vec3) {
        (Vec3::new(-5.0, 0.0, z), Vec3::new(5.0, 4.0, z + 0.5))
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let world = world_with(&[wall_at(6.0)]);
        let round = round_at(Vec3::new(0.0, 1.5, 0.0));

        let step = step_round(&world, &round, 0.0, DT);

        let strike = step.strike.expect("the wall is within the step");
        assert_eq!(strike.tag, SurfaceTag::World);
        assert!(
            (strike.point - Vec3::new(0.0, 1.5, 6.0)).length() < 1e-3,
            "{strike:?}"
        );
        assert_eq!(step.end, strike.point);
        assert!(
            (step.flight.position.z - 940.0 * DT).abs() < 1e-3,
            "the flight carries on as if unstopped: {:?}",
            step.flight
        );
    }

    #[test]
    fn a_step_that_reaches_nothing_ends_where_the_round_lands() {
        let world = world_with(&[wall_at(40.0)]);
        let round = round_at(Vec3::new(0.0, 1.5, 0.0));

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
        assert_eq!(step.end, step.flight.position);
        assert!(
            (step.end - Vec3::new(0.0, 1.5, 940.0 * DT)).length() < 1e-3,
            "{step:?}"
        );
    }

    #[test]
    fn a_step_steps_the_flight_under_the_given_gravity() {
        let world = world_with(&[]);
        let round = round_at(Vec3::new(0.0, 1.5, 0.0));

        let level = step_round(&world, &round, 0.0, DT);
        let falling = step_round(&world, &round, STANDARD_GRAVITY * 30.0, DT);

        assert_eq!(level.flight.velocity.y, 0.0);
        assert!(
            (falling.flight.velocity.y + STANDARD_GRAVITY * 30.0 * DT).abs() < 1e-3,
            "{:?}",
            falling.flight
        );
        assert!(falling.flight.position.y < level.flight.position.y);
    }

    #[test]
    fn a_wall_behind_the_round_is_not_struck() {
        let world = world_with(&[wall_at(-4.0)]);
        let round = round_at(Vec3::new(0.0, 1.5, 0.0));

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
    }

    #[test]
    fn a_step_passes_through_its_own_shooter_and_strikes_anyone_else() {
        let mut world = world_with(&[]);
        let body = world.add_character(Vec3::new(0.0, 0.915, 3.0));
        world
            .set_hit_volumes(body, &player_hit_volumes())
            .expect("the body was just added");
        world.step(DT);
        let mut round = round_at(Vec3::new(0.0, 1.5, 0.0));

        let someone_elses = step_round(&world, &round, 0.0, DT);
        round.shooter = Some(body);
        let own = step_round(&world, &round, 0.0, DT);

        let strike = someone_elses.strike.expect("the body is in the way");
        assert!(matches!(strike.tag, SurfaceTag::Player(_)), "{strike:?}");
        assert_eq!(own.strike, None);
    }
}

//! A round in flight: its state and one step of it through the physics world.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::{ShotRay, Strike, resolve_shot};

/// A round between its muzzle and whatever it ends against.
#[derive(Clone, Debug)]
pub struct RoundInFlight {
    pub flight: Flight,
    pub ballistics: Ballistics,
    /// Whose volumes never stop the round.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// Targets this round has already passed close enough to count as a near miss.
    pub near_missed: Vec<u16>,
}

/// What one step of a round did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The round one tick on, as if nothing stopped it.
    pub flight: Flight,
    /// Where the step ended: the strike point, or the new position when nothing was struck.
    pub end: Vec3,
    /// The first tagged surface between the old position and the new, if any.
    pub strike: Option<Strike>,
}

/// Steps `round` once under `gravity` m/s² downward and casts its path through `world`.
#[must_use]
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let flight = round.flight.step(&round.ballistics, gravity, dt);
    let path = flight.position - round.flight.position;
    let range = path.length();
    let strike = if range > 0.0 {
        resolve_shot(
            world,
            ShotRay {
                origin: round.flight.position,
                direction: path,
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
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, world_with};

    fn round_from(position: Vec3, velocity: Vec3) -> RoundInFlight {
        RoundInFlight {
            flight: Flight { position, velocity },
            ballistics: Ballistics {
                muzzle_velocity: 940.0,
                drag: 1.0,
            },
            shooter: None,
            from: position,
            near_missed: Vec::new(),
        }
    }

    fn wall_at_10_m() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 60.0)),
            (Vec3::new(-5.0, 0.0, 10.0), Vec3::new(5.0, 4.0, 11.0)),
        ])
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let world = wall_at_10_m();
        let round = round_from(Vec3::new(0.0, 1.6, 0.0), Vec3::new(0.0, 0.0, 940.0));

        let step = step_round(&world, &round, 9.81, DT);

        let strike = step.strike.expect("the wall is inside the 15 m step");
        assert_eq!(strike.tag, SurfaceTag::World);
        assert!((strike.point.z - 10.0).abs() < 1e-2, "{strike:?}");
        assert_eq!(step.end, strike.point);
        assert!(
            step.flight.position.z > 14.0,
            "the stepped flight is the unobstructed one: {:?}",
            step.flight
        );
    }

    #[test]
    fn a_step_through_open_air_ends_at_the_new_position() {
        let world = wall_at_10_m();
        let round = round_from(Vec3::new(0.0, 1.6, -20.0), Vec3::new(0.0, 0.0, 600.0));

        let step = step_round(&world, &round, 9.81, DT);

        // Drag 1/s over one tick leaves 600 * (1 - 1/60) = 590 m/s; gravity pulls the round
        // down by 9.81 / 60 m/s, which moves it 9.81 / 3600 m on the new velocity.
        let expected = Vec3::new(0.0, 1.6 - 9.81 / 3600.0, -20.0 + 590.0 / 60.0);
        assert_eq!(step.strike, None);
        assert_eq!(step.end, step.flight.position);
        assert!(
            step.flight.position.distance(expected) < 1e-3,
            "expected {expected:?}, got {step:?}"
        );
        assert!((step.flight.velocity.z - 590.0).abs() < 1e-2, "{step:?}");
    }
}

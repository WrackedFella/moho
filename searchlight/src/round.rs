//! A player's round in the air: the flight, whose it is and which enemies it has passed.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::{ShotRay, Strike, resolve_shot};

/// A round that has left the muzzle and not yet struck, run out of speed or left the level.
#[derive(Clone, Debug)]
pub struct RoundInFlight {
    /// Where it is and how it moves.
    pub flight: Flight,
    /// How it flies.
    pub ballistics: Ballistics,
    /// Whose volumes never stop it.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// Targets it has already counted as a near miss, so a round counts once per enemy.
    pub near_missed: Vec<u16>,
}

/// One step of a round.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The round after the step, as if nothing stopped it.
    pub flight: Flight,
    /// Where the step ended: the strike point, or the new position.
    pub end: Vec3,
    /// What the step reached, if anything.
    pub strike: Option<Strike>,
}

/// Steps `round` once under `gravity`, casting from where it was to where it goes.
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let flight = round.flight.step(&round.ballistics, gravity, dt);
    let travel = flight.position - round.flight.position;
    let length = travel.length();
    let strike = (length > 0.0)
        .then(|| {
            resolve_shot(
                world,
                ShotRay {
                    origin: round.flight.position,
                    direction: travel,
                    range: length,
                    ignore: round.shooter,
                },
            )
        })
        .flatten();
    let end = strike.map_or(flight.position, |strike| strike.point);
    RoundStep {
        flight,
        end,
        strike,
    }
}

#[cfg(test)]
mod tests {
    use searchlight_rules::STANDARD_GRAVITY;

    use super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, world_with};

    fn round_from(origin: Vec3) -> RoundInFlight {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 1.0,
        };
        RoundInFlight {
            flight: Flight::fired(origin, Vec3::Z, &ballistics),
            ballistics,
            shooter: None,
            from: origin,
            near_missed: Vec::new(),
        }
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let wall = (Vec3::new(-5.0, 0.0, 10.0), Vec3::new(5.0, 4.0, 11.0));
        let distant = (Vec3::new(-5.0, 0.0, 30.0), Vec3::new(5.0, 4.0, 31.0));
        let near_world = world_with(&[wall]);
        let far_world = world_with(&[distant]);
        let round = round_from(Vec3::new(0.0, 1.6, 0.0));
        let unobstructed = round.flight.step(&round.ballistics, STANDARD_GRAVITY, DT);

        let stopped = step_round(&near_world, &round, STANDARD_GRAVITY, DT);
        let free = step_round(&far_world, &round, STANDARD_GRAVITY, DT);

        let strike = stopped.strike.expect("the wall is in the step's way");
        assert_eq!(strike.tag, SurfaceTag::World);
        assert!((strike.point.z - 10.0).abs() < 1e-3, "{strike:?}");
        assert_eq!(stopped.end, strike.point);
        assert_eq!(stopped.flight, unobstructed);
        assert_eq!(free.strike, None);
        assert_eq!(free.end, unobstructed.position);
        assert_eq!(free.flight, unobstructed);
    }
}

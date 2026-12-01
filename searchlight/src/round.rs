//! A round in flight and one step of it through the physics world.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::{ShotRay, Strike, resolve_shot};

/// A round that has left the muzzle and not yet struck anything.
#[derive(Clone, Debug)]
pub struct RoundInFlight {
    /// Where the round is and how it moves.
    pub flight: Flight,
    /// How the round flies.
    pub ballistics: Ballistics,
    /// The character whose own volumes never stop the round.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// Targets the round has already counted a near miss for.
    pub near_missed: Vec<u16>,
}

/// What one step of a round came to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The round after the step, as if nothing had stopped it.
    pub flight: Flight,
    /// The strike point if the step struck something, else the new position.
    pub end: Vec3,
    /// The first surface the step reached, if any.
    pub strike: Option<Strike>,
}

/// Steps `round` once under `gravity` (m/s²) for `dt` seconds and casts from where it was to
/// where it got, through [`crate::shot::resolve_shot`].
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let flight = round.flight.step(&round.ballistics, gravity, dt);
    let travel = flight.position - round.flight.position;
    let range = travel.length();
    // A round that did not move has nothing to cast along.
    let strike = (range > 0.0)
        .then(|| {
            resolve_shot(
                world,
                ShotRay {
                    origin: round.flight.position,
                    direction: travel,
                    range,
                    ignore: round.shooter,
                },
            )
        })
        .flatten();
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

    fn round_at(position: Vec3, velocity: Vec3, drag: f32) -> RoundInFlight {
        RoundInFlight {
            flight: Flight { position, velocity },
            ballistics: Ballistics {
                muzzle_velocity: velocity.length(),
                drag,
            },
            shooter: None,
            from: position,
            near_missed: Vec::new(),
        }
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let world = world_with(&[(Vec3::new(-5.0, 0.0, 5.0), Vec3::new(5.0, 3.0, 6.0))]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 600.0), 0.0);

        let step = step_round(&world, &round, 0.0, DT);

        let strike = step
            .strike
            .expect("the wall is 5 m ahead, the step is 10 m");
        assert_eq!(strike.tag, SurfaceTag::World);
        assert!((strike.point.z - 5.0).abs() < 1e-3, "{strike:?}");
        assert!((strike.distance - 5.0).abs() < 1e-3, "{strike:?}");
        assert_eq!(step.end, strike.point);
        assert!((step.flight.position.z - 10.0).abs() < 1e-3, "{step:?}");
    }

    #[test]
    fn a_step_through_open_air_ends_at_the_new_position() {
        let world = world_with(&[(Vec3::new(-5.0, 0.0, 50.0), Vec3::new(5.0, 3.0, 51.0))]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 600.0), 0.0);

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
        assert_eq!(step.end, step.flight.position);
        assert!((step.end.z - 10.0).abs() < 1e-3, "{step:?}");
    }

    #[test]
    fn a_step_advances_the_flight_by_the_ballistics_step() {
        let world = world_with(&[]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 600.0), 2.0);

        let step = step_round(&world, &round, 9.81, DT);

        // Drag takes 2/60 of 600 m/s, gravity 9.81/60 m/s; the position moves by the new velocity.
        let velocity = step.flight.velocity;
        let position = step.flight.position;
        assert!(
            velocity.abs_diff_eq(Vec3::new(0.0, -0.1635, 580.0), 1e-3),
            "{velocity:?}"
        );
        assert!(
            position.abs_diff_eq(Vec3::new(0.0, 0.99728, 9.6667), 1e-3),
            "{position:?}"
        );
    }

    #[test]
    fn a_step_never_strikes_its_shooter() {
        let mut world = world_with(&[]);
        let shooter = world.add_character(Vec3::new(0.0, 1.0, 0.0));
        world
            .set_hit_volumes(shooter, &crate::sim::player_hit_volumes())
            .expect("the shooter was just added");
        world.step(DT);
        let mut round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 600.0), 0.0);
        round.shooter = Some(shooter);

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
    }
}

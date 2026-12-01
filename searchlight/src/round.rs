//! A player's round in flight: stepped along its path and cast against the world each tick.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::{ShotRay, Strike, resolve_shot};

/// A round that has left the muzzle and not yet struck anything or run out.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundInFlight {
    /// Where the round is and how it moves.
    pub flight: Flight,
    /// The flight numbers of the round fired.
    pub ballistics: Ballistics,
    /// Whose volumes never stop the round: the character that fired it.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// The targets this round has already passed close enough to count as a near miss.
    pub near_missed: Vec<u16>,
}

/// One step of a round: where it goes next and what, if anything, it struck on the way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The round after the step.
    pub flight: Flight,
    /// The strike point, or the new position when nothing was struck.
    pub end: Vec3,
    /// The first surface struck between the old and the new position.
    pub strike: Option<Strike>,
}

/// Steps `round` once by `dt` seconds under `gravity` (m/s squared) and casts the segment it
/// travels against `world`.
#[must_use]
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let flight = round.flight.step(&round.ballistics, gravity, dt);
    let path = flight.position - round.flight.position;
    let length = path.length();
    let strike = (length > 0.0)
        .then(|| {
            resolve_shot(
                world,
                ShotRay {
                    origin: round.flight.position,
                    direction: path,
                    range: length,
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
    use crate::sim::player_hit_volumes;
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, world_with};

    fn round_at(position: Vec3, direction: Vec3) -> RoundInFlight {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        };
        RoundInFlight {
            flight: Flight::fired(position, direction, &ballistics),
            ballistics,
            shooter: None,
            from: position,
            near_missed: Vec::new(),
        }
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let world = world_with(&[(Vec3::new(-5.0, 0.0, 10.0), Vec3::new(5.0, 5.0, 11.0))]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Z);

        let step = step_round(&world, &round, 0.0, DT);

        let strike = step.strike.expect("the round passes through the wall");
        assert_eq!(strike.tag, SurfaceTag::World);
        assert!((step.end.z - 10.0).abs() < 1e-3, "{}", step.end);
        assert_eq!(step.end, strike.point);
        assert!((strike.distance - 10.0).abs() < 1e-3, "{}", strike.distance);
    }

    /// A floor and a player-shaped shooter standing on it at the origin.
    fn world_with_a_shooter() -> (PhysicsWorld, CharacterHandle) {
        let mut world = world_with(&[(Vec3::new(-5.0, -1.0, -5.0), Vec3::new(5.0, 0.0, 5.0))]);
        let shooter = world.add_character(Vec3::new(0.0, 0.915, 0.0));
        world
            .set_hit_volumes(shooter, &player_hit_volumes())
            .expect("the shooter was just added");
        world.step(DT);
        (world, shooter)
    }

    #[test]
    fn a_round_fired_down_through_its_shooter_strikes_the_floor_beyond() {
        let (world, shooter) = world_with_a_shooter();
        let round = RoundInFlight {
            shooter: Some(shooter),
            ..round_at(Vec3::new(0.0, 2.5, 0.0), Vec3::NEG_Y)
        };

        let step = step_round(&world, &round, 0.0, DT);

        let strike = step.strike.expect("the round reaches the floor");
        assert_eq!(strike.tag, SurfaceTag::World, "{strike:?}");
        assert!(step.end.y.abs() < 1e-3, "{}", step.end);
    }

    #[test]
    fn the_same_round_from_a_stranger_strikes_the_body_it_passes_through() {
        let (world, _) = world_with_a_shooter();
        let round = round_at(Vec3::new(0.0, 2.5, 0.0), Vec3::NEG_Y);

        let step = step_round(&world, &round, 0.0, DT);

        let strike = step.strike.expect("the round strikes something");
        assert!(matches!(strike.tag, SurfaceTag::Player(_)), "{strike:?}");
    }

    #[test]
    fn a_step_through_open_air_ends_at_the_new_position() {
        let world = world_with(&[(Vec3::new(-5.0, 0.0, 30.0), Vec3::new(5.0, 5.0, 31.0))]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Z);

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
        assert_eq!(step.end, step.flight.position);
        assert!(
            (step.flight.position.z - 940.0 * DT).abs() < 1e-3,
            "{}",
            step.flight.position
        );
    }

    #[test]
    fn a_step_moves_the_round_under_gravity() {
        let world = world_with(&[]);
        let round = round_at(Vec3::new(0.0, 1.0, 0.0), Vec3::Z);

        let step = step_round(&world, &round, 9.81, DT);

        assert!(step.flight.velocity.y < 0.0, "{}", step.flight.velocity);
        assert!(step.flight.position.y < 1.0, "{}", step.flight.position);
    }
}

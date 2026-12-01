//! One round in flight: its state and the single step that moves it and finds what it strikes.

use glam::Vec3;
use moho_physics::{CharacterHandle, PhysicsWorld};
use searchlight_rules::{Ballistics, Flight};

use crate::shot::Strike;

/// A round that has left its muzzle and not yet struck anything or run out.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundInFlight {
    /// Where it is and how it moves.
    pub flight: Flight,
    /// What it does in the air.
    pub ballistics: Ballistics,
    /// The character that fired it, whose own volumes never stop it.
    pub shooter: Option<CharacterHandle>,
    /// Where the shooter stood when firing.
    pub from: Vec3,
    /// Targets this round has already passed close enough to count as a near miss.
    pub near_missed: Vec<u16>,
}

/// What one step of a round did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundStep {
    /// The flight after the step, whether or not the round struck something.
    pub flight: Flight,
    /// The strike point, or the new position when nothing was struck.
    pub end: Vec3,
    /// The first surface between the old and the new position.
    pub strike: Option<Strike>,
}

/// Steps `round` once under `gravity` for `dt` seconds and casts from its old position to its
/// new one through `world`.
#[must_use]
pub fn step_round(world: &PhysicsWorld, round: &RoundInFlight, gravity: f32, dt: f32) -> RoundStep {
    let _ = (world, round, gravity, dt);
    todo!("round::step_round")
}

#[cfg(test)]
mod tests {
    use searchlight_rules::BodyPart;

    use super::*;
    use crate::sim::dummy_hit_volumes;
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, world_with};

    fn rifle_round(origin: Vec3, direction: Vec3) -> RoundInFlight {
        let ballistics = Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        };
        RoundInFlight {
            flight: Flight::fired(origin, direction, &ballistics),
            ballistics,
            shooter: None,
            from: origin,
            near_missed: Vec::new(),
        }
    }

    fn floor_and_wall() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(-5.0, 0.0, 5.0), Vec3::new(5.0, 4.0, 6.0)),
        ])
    }

    #[test]
    fn a_step_into_a_wall_ends_at_the_wall() {
        let world = floor_and_wall();
        // (what is struck, origin, direction, the struck coordinate and where it is struck)
        let cases: [(&str, Vec3, Vec3, fn(Vec3) -> f32, f32); 2] = [
            ("wall", Vec3::new(0.0, 1.5, 0.0), Vec3::Z, |p| p.z, 5.0),
            (
                "floor",
                Vec3::new(0.0, 1.0, -20.0),
                Vec3::new(0.0, -1.0, 1.0),
                |p| p.y,
                0.0,
            ),
        ];
        for (what, origin, direction, coordinate, expected) in cases {
            let round = rifle_round(origin, direction);

            let step = step_round(&world, &round, 0.0, DT);

            let strike = step
                .strike
                .unwrap_or_else(|| panic!("{what}: the round struck nothing"));
            assert_eq!(strike.tag, SurfaceTag::World, "{what}");
            assert!(
                (coordinate(strike.point) - expected).abs() < 1e-3,
                "{what}: {strike:?}"
            );
            assert_eq!(step.end, strike.point, "{what}");
            assert!(
                step.flight.position.distance(origin) > 10.0,
                "{what}: the flight still reports where the step took it: {:?}",
                step.flight
            );
        }
    }

    #[test]
    fn a_step_in_the_open_ends_where_it_lands() {
        let world = floor_and_wall();
        let round = rifle_round(Vec3::new(0.0, 1.5, -20.0), Vec3::Z);

        let step = step_round(&world, &round, 0.0, DT);

        assert_eq!(step.strike, None);
        assert_eq!(step.end, step.flight.position);
        assert!((step.flight.position.z - (-20.0 + 940.0 * DT)).abs() < 1e-2);
    }

    #[test]
    fn a_step_moves_the_flight_as_the_rules_do() {
        let world = floor_and_wall();
        let mut round = rifle_round(Vec3::new(0.0, 1.5, -20.0), Vec3::Z);
        round.ballistics.drag = 1.0;

        let step = step_round(&world, &round, 9.81, DT);

        assert_eq!(step.flight, round.flight.step(&round.ballistics, 9.81, DT));
    }

    #[test]
    fn a_step_that_stops_short_of_a_wall_strikes_nothing() {
        let world = floor_and_wall();
        let round = rifle_round(Vec3::new(0.0, 1.5, -12.0), Vec3::Z);

        let step = step_round(&world, &round, 0.0, DT);

        assert!(step.strike.is_none(), "the wall is 17 m away: {step:?}");
    }

    #[test]
    fn a_step_passes_its_shooter_but_strikes_anyone_else() {
        let mut world = floor_and_wall();
        let dummy = world.add_character(Vec3::new(0.0, 1.0, 3.0));
        world
            .set_hit_volumes(dummy, &dummy_hit_volumes(0))
            .expect("the dummy was just added");
        world.step(DT);
        let aimed = Vec3::new(0.0, 1.2, 0.0);
        let mut round = rifle_round(aimed, Vec3::Z);

        let by_a_stranger = step_round(&world, &round, 0.0, DT);
        round.shooter = Some(dummy);
        let by_the_dummy = step_round(&world, &round, 0.0, DT);

        let struck = by_a_stranger.strike.expect("the dummy is in the way");
        assert_eq!(
            struck.tag,
            SurfaceTag::Part {
                target: 0,
                part: BodyPart::Torso
            }
        );
        assert!((struck.point.z - 3.0).abs() < 0.5, "{struck:?}");
        let past = by_the_dummy.strike.expect("the wall behind it");
        assert_eq!(
            past.tag,
            SurfaceTag::World,
            "the shooter's own volumes are ignored"
        );
    }
}

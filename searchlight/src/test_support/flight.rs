use std::sync::Arc;

use super::DT;
use crate::assets_root;
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim};

/// Ticks a helper waits for a round to land or end before giving up; a round in the shipped
/// arena lives well under a second.
const FLIGHT_TICK_CAP: usize = 600;

/// The command for every tick after `first`: nothing pressed, `first`'s host levels kept.
fn follow_up(first: &SearchlightCommand) -> SearchlightCommand {
    SearchlightCommand {
        god_mode: first.god_mode,
        forced_grade: first.forced_grade,
        simple: first.simple,
        round_gravity: first.round_gravity,
        load_ticks: first.load_ticks,
        ..SearchlightCommand::default()
    }
}

/// Ticks `sim` once with `first`, then on with nothing pressed until a tick reports a
/// [`Feedback::Hit`] or the cap runs out. Returns all feedback in order, drained.
pub(crate) fn run_until_hit(sim: &mut SearchlightSim, first: &SearchlightCommand) -> Vec<Feedback> {
    let rest = follow_up(first);
    let mut all = Vec::new();
    let mut command = first;
    for _ in 0..FLIGHT_TICK_CAP {
        sim.tick(command, DT);
        let tick = sim.drain_feedback();
        let hit = tick.iter().any(|fb| matches!(fb, Feedback::Hit { .. }));
        all.extend(tick);
        if hit {
            break;
        }
        command = &rest;
    }
    all
}

/// Ticks `sim` once with `first`, then on with nothing pressed until no round is in flight, so
/// a later hit or miss cannot pass unseen. Returns all feedback in order, drained.
///
/// # Panics
/// If a round is still in flight when the cap runs out.
pub(crate) fn run_until_settled(
    sim: &mut SearchlightSim,
    first: &SearchlightCommand,
) -> Vec<Feedback> {
    let rest = follow_up(first);
    let mut all = Vec::new();
    let mut command = first;
    for _ in 0..FLIGHT_TICK_CAP {
        sim.tick(command, DT);
        all.extend(sim.drain_feedback());
        if sim.rounds_in_flight().is_empty() {
            return all;
        }
        command = &rest;
    }
    panic!("a round was still in flight after {FLIGHT_TICK_CAP} ticks");
}

/// The full body, with its head, that enemies are drawn as: `body::BODY` from the committed
/// assets.
pub(crate) fn enemy_body_model() -> Arc<moho_level::Model> {
    let path = assets_root().join(crate::body::BODY);
    Arc::new(moho_level::load_model(&path).expect("the placeholder full body loads"))
}

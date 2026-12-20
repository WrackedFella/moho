//! tracers

use super::{Duration, Join, MarkStyle, RoundTrace, Stage, StreakStyle, Vec3, streak_head};

/// How long a tracer streak is, in metres.
pub(super) const TRACER_LENGTH: f32 = 3.0;

/// How wide a tracer streak is, in metres.
const TRACER_WIDTH: f32 = 0.03;

/// How long an ended tracer takes to fade, so a flight of two to four ticks still reads.
const TRACER_FADE: Duration = Duration::from_millis(150);

/// The streak a round in flight is drawn as.
fn tracer_style(material: u32) -> StreakStyle {
    StreakStyle {
        fade: TRACER_FADE,
        ..StreakStyle::new(TRACER_LENGTH, TRACER_WIDTH, material)
    }
}

/// Bullet mark appearance; `material` is the stage's own.
pub(super) fn impact_style(material: u32) -> MarkStyle {
    MarkStyle {
        size: 0.05,
        material,
        lifetime: Duration::from_secs(20),
        fade: Duration::from_secs(2),
    }
}

impl Stage {
    /// Takes in the traces of one tick. Those of ticks no frame has drawn yet merge by round id,
    /// the later tick winning, so a round that stopped between two frames keeps its end; the
    /// first tick after a frame starts afresh.
    pub(super) fn absorb_traces(&mut self, traces: &[RoundTrace]) {
        if std::mem::take(&mut self.traces_shown) {
            self.traces.clear();
        }
        for trace in traces {
            self.launches.entry(trace.id).or_insert(trace.from);
            match self.traces.iter_mut().find(|held| held.id == trace.id) {
                Some(held) => *held = *trace,
                None => self.traces.push(*trace),
            }
        }
    }

    /// Ends every tracer and forgets the traces, for a sim whose rounds are gone or frozen.
    pub(super) fn end_tracers(&mut self) {
        let effects = self.scene.effects_mut();
        for handle in std::mem::take(&mut self.tracers).into_values() {
            effects.end(handle);
        }
        self.launches.clear();
        self.joins.clear();
        self.traces.clear();
        self.traces_shown = false;
    }

    /// Draws one streak per absorbed trace, placed `alpha` of the way along its step, and ends
    /// the streak of each round that stopped or is no longer traced. An ended trace stays held
    /// until the next tick, so its streak is kept, ended, until it goes.
    ///
    /// `muzzle` is this frame's drawn muzzle, or `None` with no held body, when each round's
    /// launch point stands in for it. A streak's back end stays on the muzzle (see
    /// [`streak_head`]); a round that stopped within a streak of it draws none.
    pub(super) fn show_tracers(&mut self, alpha: f32, muzzle: Option<Vec3>) {
        let style = tracer_style(self.tracer_material);
        let effects = self.scene.effects_mut();
        let traces = &self.traces;
        self.traces_shown = true;
        for trace in traces {
            let join = *self.joins.entry(trace.id).or_insert_with(|| {
                let launch = self.launches.get(&trace.id).copied().unwrap_or(trace.from);
                Join {
                    launch,
                    gap: muzzle.unwrap_or(launch) - launch,
                }
            });
            let muzzle = muzzle.unwrap_or(join.launch);
            let at = if trace.ended {
                trace.to
            } else {
                trace.from.lerp(trace.to, alpha)
            };
            let head = streak_head(&join, at, trace.heading, muzzle, trace.ended, TRACER_LENGTH);
            if let Some(head) = head {
                let handle = *self
                    .tracers
                    .entry(trace.id)
                    .or_insert_with(|| effects.begin_streak(style));
                effects.place_streak(handle, head, trace.heading);
            }
            let Some(&handle) = self.tracers.get(&trace.id) else {
                continue;
            };
            if trace.ended {
                effects.end(handle);
            }
        }
        self.tracers.retain(|id, handle| {
            let traced = traces.iter().any(|trace| trace.id == *id);
            if !traced {
                effects.end(*handle);
            }
            traced
        });
        let traced = |id: &u32| traces.iter().any(|trace| trace.id == *id);
        self.launches.retain(|id, _| traced(id));
        self.joins.retain(|id, _| traced(id));
    }
}

#[cfg(test)]
mod tests {

    use glam::Vec3;

    use crate::game::test_fixtures::*;
    use crate::game::*;

    #[test]
    fn a_round_first_drawn_without_a_muzzle_never_draws_behind_a_later_frames_muzzle() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let trace = RoundTrace {
            id: 7,
            from: launch,
            to: launch + Vec3::Z * 15.0,
            heading: Vec3::Z,
            ended: false,
        };
        let mut game = tracer_game(&[], tracer_config());
        let mut renderer = TracerRenderer::default();
        let view = (Mat4::IDENTITY, Vec3::ZERO);
        game.stage.absorb_traces(&[trace]);
        game.stage.show_tracers(0.0, None);
        game.stage.draw_at(&mut renderer, view, 60.0);
        let first = tracers_in(&renderer);
        let [first] = first.as_slice() else {
            panic!("{} streaks on the first frame", first.len());
        };
        assert!(tracer_back_end(first).distance(launch) < 1e-3);
        let muzzle = launch + Vec3::new(0.1, -0.2, 0.4);

        for alpha in [0.0, 0.1, 0.2, 0.5] {
            game.stage.show_tracers(alpha, Some(muzzle));
            game.stage.draw_at(&mut renderer, view, 60.0);

            let streaks = tracers_in(&renderer);
            let [streak] = streaks.as_slice() else {
                panic!("alpha {alpha}: {} streaks", streaks.len());
            };
            let behind = (tracer_back_end(streak) - muzzle).dot(Vec3::Z);
            assert!(
                behind >= -1e-3,
                "alpha {alpha}: the streak reaches {} m behind the muzzle",
                -behind
            );
        }
    }
}

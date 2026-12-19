//! The player's sprint pool: it drains while sprinting, recovers otherwise, and an empty pool
//! winds the player until it has recovered a fraction of the pool.

/// How the pool recovers and when an emptied pool lets sprint start again, from data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaminaTuning {
    /// Seconds of sprint gained per second not sprinting.
    pub recovery_per_second: f32,
    /// The fraction of the pool a winded player must recover to before sprinting again.
    pub restart_fraction: f32,
}

/// What the player is asking for and doing on a tick, as far as sprinting is concerned.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SprintIntent {
    /// The sprint input is held.
    pub held: bool,
    /// Forward move input; below 0 is a backward part, which cannot sprint.
    pub forward: f32,
    /// Sideways move input; with no backward part, a strafe or forward diagonal can sprint.
    pub right: f32,
    /// A lean is held or the body is still leaned.
    pub leaning: bool,
    /// The player is settled standing and wants to stay standing.
    pub standing: bool,
}

/// How much sprint the player has left, in seconds, and whether an empty pool still holds sprint
/// back. Sim state, never derived: saved with the rest of the sim.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamina {
    current: f32,
    winded: bool,
}

impl Stamina {
    /// A full pool of `pool` seconds, not winded.
    #[must_use]
    pub fn full(pool: f32) -> Self {
        Self {
            current: pool,
            winded: false,
        }
    }

    /// Seconds of sprint left.
    #[must_use]
    pub fn current(&self) -> f32 {
        self.current
    }

    /// Whether the pool ran empty and has not yet recovered to the restart fraction.
    #[must_use]
    pub fn winded(&self) -> bool {
        self.winded
    }

    /// Whether stamina alone allows a sprint: not winded and something left.
    #[must_use]
    pub fn can_sprint(&self) -> bool {
        !self.winded && self.current > 0.0
    }

    /// Whether the player may sprint this tick, the one predicate over every sprint condition:
    /// the key is held, the move has no backward part and some movement (forward, sideways or a
    /// forward diagonal), the player is standing and not leaning, `pool` (the resolved pool) is
    /// above 0, and stamina allows it.
    #[must_use]
    pub fn may_sprint(&self, pool: f32, intent: &SprintIntent) -> bool {
        intent.held
            && intent.forward >= 0.0
            && (intent.forward > 0.0 || intent.right != 0.0)
            && !intent.leaning
            && intent.standing
            && pool > 0.0
            && self.can_sprint()
    }

    /// This pool after `dt` seconds: it drains one second per second while `sprinting`, recovers
    /// at the tuned rate otherwise, and is held between 0 and `pool`. Reaching 0 sets the winded
    /// latch; it clears once the pool is at or above the restart fraction of `pool`.
    pub fn step(&mut self, sprinting: bool, pool: f32, dt: f32, tuning: &StaminaTuning) {
        let change = if sprinting {
            -dt
        } else {
            tuning.recovery_per_second * dt
        };
        let before = self.current;
        self.current = (self.current + change).clamp(0.0, pool.max(0.0));
        let emptied = before > 0.0 && self.current <= 0.0;
        if emptied {
            self.winded = true;
        } else if self.winded && pool > 0.0 && self.current >= tuning.restart_fraction * pool {
            self.winded = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TUNING: StaminaTuning = StaminaTuning {
        recovery_per_second: 2.0,
        restart_fraction: 0.5,
    };

    fn run(stamina: &mut Stamina, sprinting: bool, pool: f32, dt: f32, steps: u32) {
        for _ in 0..steps {
            stamina.step(sprinting, pool, dt, &TUNING);
        }
    }

    /// A pool of 4 s sprinted on for `half_seconds` half-second steps.
    fn drained_by(half_seconds: u32) -> Stamina {
        let mut stamina = Stamina::full(4.0);
        run(&mut stamina, true, 4.0, 0.5, half_seconds);
        stamina
    }

    #[test]
    fn empty_stamina_latches_winded_until_the_restart_fraction() {
        let mut stamina = drained_by(7);
        let before_empty = (stamina.current(), stamina.winded(), stamina.can_sprint());

        run(&mut stamina, true, 4.0, 0.5, 1);
        let at_empty = (stamina.current(), stamina.winded(), stamina.can_sprint());
        run(&mut stamina, false, 4.0, 0.25, 3);
        let below_restart = (stamina.current(), stamina.winded(), stamina.can_sprint());
        run(&mut stamina, false, 4.0, 0.25, 1);
        let at_restart = (stamina.current(), stamina.winded(), stamina.can_sprint());

        assert_eq!(before_empty, (0.5, false, true));
        assert_eq!(at_empty, (0.0, true, false));
        assert_eq!(
            below_restart,
            (1.5, true, false),
            "1.5 s of a 4 s pool is under the 0.5 restart fraction (2 s)"
        );
        assert_eq!(at_restart, (2.0, false, true));
    }

    #[test]
    fn half_stamina_is_full_after_the_recovery_time() {
        let mut stamina = drained_by(4);

        run(&mut stamina, false, 4.0, 0.5, 1);
        let one_step = stamina.current();
        run(&mut stamina, false, 4.0, 0.5, 1);
        let recovery_time = stamina.current();
        run(&mut stamina, false, 4.0, 0.5, 3);
        let well_after = stamina.current();

        assert_eq!(
            one_step, 3.0,
            "2 s per second of recovery over half a second"
        );
        assert_eq!(
            recovery_time, 4.0,
            "2 s of a 4 s pool at 2 s per second is 1 s"
        );
        assert_eq!(well_after, 4.0, "recovery stops at the pool");
    }

    const FORWARD: SprintIntent = SprintIntent {
        held: true,
        forward: 1.0,
        right: 0.0,
        leaning: false,
        standing: true,
    };

    #[test]
    fn a_held_straight_forward_sprint_with_stamina_is_allowed() {
        assert!(Stamina::full(4.0).may_sprint(4.0, &FORWARD));
    }

    #[test]
    fn sprint_is_refused_when_the_key_is_not_held() {
        let intent = SprintIntent {
            held: false,
            ..FORWARD
        };

        assert!(!Stamina::full(4.0).may_sprint(4.0, &intent));
    }

    #[test]
    fn sprint_is_refused_backward_and_on_back_diagonals() {
        for (forward, right) in [(-1.0, 0.0), (-1.0, 1.0), (-1.0, -1.0), (-0.1, 0.0)] {
            let intent = SprintIntent {
                forward,
                right,
                ..FORWARD
            };

            assert!(
                !Stamina::full(4.0).may_sprint(4.0, &intent),
                "({forward}, {right})"
            );
        }
    }

    #[test]
    fn sprint_is_allowed_sideways_and_on_forward_diagonals() {
        for (forward, right) in [(0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0)] {
            let intent = SprintIntent {
                forward,
                right,
                ..FORWARD
            };

            assert!(
                Stamina::full(4.0).may_sprint(4.0, &intent),
                "({forward}, {right})"
            );
        }
    }

    #[test]
    fn no_movement_does_not_sprint() {
        let intent = SprintIntent {
            forward: 0.0,
            right: 0.0,
            ..FORWARD
        };
        let mut stamina = Stamina::full(4.0);

        let allowed = stamina.may_sprint(4.0, &intent);
        stamina.step(allowed, 4.0, 0.5, &TUNING);

        assert!(!allowed);
        assert_eq!(stamina.current(), 4.0, "no drain");
    }

    #[test]
    fn sprint_is_refused_while_leaning() {
        let intent = SprintIntent {
            leaning: true,
            ..FORWARD
        };

        assert!(!Stamina::full(4.0).may_sprint(4.0, &intent));
    }

    #[test]
    fn sprint_is_refused_while_not_standing() {
        let intent = SprintIntent {
            standing: false,
            ..FORWARD
        };

        assert!(!Stamina::full(4.0).may_sprint(4.0, &intent));
    }

    #[test]
    fn sprint_is_refused_on_a_zero_pool_even_with_stamina_left() {
        assert!(!Stamina::full(4.0).may_sprint(0.0, &FORWARD));
    }

    #[test]
    fn sprint_is_refused_while_winded() {
        let winded = drained_by(8);

        assert!(!winded.may_sprint(4.0, &FORWARD));
    }

    #[test]
    fn a_pool_at_exactly_zero_cannot_sprint_though_not_winded() {
        let stamina = Stamina::full(0.0);

        assert!(!stamina.winded());
        assert!(!stamina.can_sprint());
    }

    #[test]
    fn a_pool_that_starts_empty_is_not_winded_when_it_grows() {
        let mut stamina = Stamina::full(0.0);

        run(&mut stamina, false, 0.0, 0.25, 1);
        let capped_winded = stamina.winded();
        run(&mut stamina, false, 5.0, 0.25, 1);

        assert!(!capped_winded, "nothing fell from above 0");
        assert_eq!(stamina.current(), 0.5);
        assert!(!stamina.winded());
        assert!(stamina.can_sprint());
    }

    #[test]
    fn a_winded_player_stays_winded_through_a_zero_pool_until_the_fraction() {
        let mut stamina = drained_by(8);

        run(&mut stamina, false, 0.0, 0.25, 1);
        let capped = (stamina.current(), stamina.winded());
        run(&mut stamina, false, 4.0, 0.25, 1);

        assert_eq!(capped, (0.0, true), "a zero pool does not clear the latch");
        assert_eq!(stamina.current(), 0.5);
        assert!(stamina.winded(), "0.5 s is under the 2 s restart");
        assert!(!stamina.can_sprint());
    }

    #[test]
    fn draining_stops_at_zero() {
        let mut stamina = Stamina::full(4.0);

        run(&mut stamina, true, 4.0, 10.0, 1);

        assert_eq!(stamina.current(), 0.0);
        assert!(stamina.winded());
    }

    #[test]
    fn sprinting_drains_one_second_per_second() {
        let mut stamina = Stamina::full(4.0);

        run(&mut stamina, true, 4.0, 0.25, 4);

        assert_eq!(stamina.current(), 3.0);
    }

    #[test]
    fn a_lower_pool_clamps_current() {
        let mut resting = Stamina::full(5.0);
        let mut sprinting = Stamina::full(5.0);

        run(&mut resting, false, 3.0, 0.5, 1);
        run(&mut sprinting, true, 3.0, 0.5, 1);

        assert_eq!(resting.current(), 3.0);
        assert_eq!(
            sprinting.current(),
            3.0,
            "drain first (4.5), then clamp to the pool"
        );
    }

    #[test]
    fn a_zero_pool_leaves_nothing_to_sprint_on() {
        let mut stamina = Stamina::full(5.0);

        run(&mut stamina, false, 0.0, 0.5, 1);

        assert_eq!(stamina.current(), 0.0);
        assert!(!stamina.can_sprint());
    }
}

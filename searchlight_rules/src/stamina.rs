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

/// How much sprint the player has left, in seconds, and whether an empty pool still holds sprint
/// back. Sim state: saved with the sim, never derived.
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

    /// `stamina` after `steps` steps of `dt` seconds.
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

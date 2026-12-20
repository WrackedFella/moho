//! How the rifle is carried: shouldered or low-ready by the player's choice, and lowered by a
//! sprint. One rule decides when it can fire: after any lowering, a raise must run first.

use serde::{Deserialize, Serialize};

/// The carry the player picked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Chosen {
    #[default]
    Shouldered,
    LowReady,
}

/// Where the rifle is between up and down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Shouldered and ready: the only phase that can fire.
    #[default]
    Up,
    /// Going down; `left` more ticks until it is down.
    Lowering { left: u32 },
    /// Fully lowered.
    Down,
    /// Coming up; `left` more ticks until it is up. `armed` is set by a fire press that
    /// started or joined this raise, so a pull still held at the end releases a round.
    Raising { left: u32, armed: bool },
}

/// A change of the chosen carry, from the carry key by its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryRequest {
    /// Flip between shouldered and low-ready.
    Toggle,
    /// Choose low-ready.
    Lower,
    /// Choose shouldered.
    Raise,
}

/// What the player did this tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CarryInput {
    pub request: Option<CarryRequest>,
    /// Fire went down on this tick.
    pub fire_pressed: bool,
    /// Fire is down on this tick.
    pub fire_held: bool,
    pub aiming: bool,
    pub sprinting: bool,
}

/// How many ticks a lowering and a raise take; zero skips the phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CarryTuning {
    pub lower_ticks: u32,
    pub raise_ticks: u32,
}

/// What one tick of the carry means for the trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CarryOutcome {
    /// The rifle is up and may fire.
    pub may_fire: bool,
    /// A pull that started the raise is still held as it ends: release a round now.
    pub release_pull: bool,
}

/// How the carried rifle is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CarryPose {
    Shouldered,
    Lowering,
    LowReady,
    SprintLow,
    Raising,
}

/// The carry state: the choice and the phase. Starts shouldered and up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RifleCarry {
    chosen: Chosen,
    phase: Phase,
}

impl RifleCarry {
    /// The carry the player picked.
    #[must_use]
    pub fn chosen(&self) -> Chosen {
        self.chosen
    }

    /// Where the rifle is between up and down.
    #[must_use]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Runs one tick of the rule.
    ///
    /// A phase that starts on this tick is not counted down on it, so a raise started on tick
    /// `t` is up on tick `t + raise_ticks`; zero ticks skip the phase.
    pub fn step(&mut self, input: &CarryInput, tuning: &CarryTuning) -> CarryOutcome {
        match input.request {
            Some(CarryRequest::Toggle) => {
                self.chosen = match self.chosen {
                    Chosen::Shouldered => Chosen::LowReady,
                    Chosen::LowReady => Chosen::Shouldered,
                };
            }
            Some(CarryRequest::Lower) => self.chosen = Chosen::LowReady,
            Some(CarryRequest::Raise) => self.chosen = Chosen::Shouldered,
            None => {}
        }
        if self.chosen == Chosen::LowReady
            && !input.sprinting
            && (input.fire_pressed || input.aiming)
        {
            self.chosen = Chosen::Shouldered;
        }

        let wants_down = input.sprinting || self.chosen == Chosen::LowReady;
        let fire_held = input.fire_held;
        let (phase, release_pull) = match self.phase {
            Phase::Up | Phase::Raising { .. } if wants_down => {
                let lowering = if tuning.lower_ticks == 0 {
                    Phase::Down
                } else {
                    Phase::Lowering {
                        left: tuning.lower_ticks,
                    }
                };
                (lowering, false)
            }
            Phase::Down | Phase::Lowering { .. } if !wants_down => {
                Self::raising(tuning.raise_ticks, input.fire_pressed, fire_held)
            }
            Phase::Lowering { left } if left <= 1 => (Phase::Down, false),
            Phase::Lowering { left } => (Phase::Lowering { left: left - 1 }, false),
            Phase::Raising { left, armed } => Self::raising(
                left.saturating_sub(1),
                armed || input.fire_pressed,
                fire_held,
            ),
            phase @ (Phase::Up | Phase::Down) => (phase, false),
        };
        self.phase = phase;

        CarryOutcome {
            may_fire: phase == Phase::Up,
            release_pull,
        }
    }

    /// The phase with `left` raise ticks to go, and whether a held pull releases: when none are
    /// left the rifle is up, and an armed pull still held fires.
    fn raising(left: u32, armed: bool, fire_held: bool) -> (Phase, bool) {
        if left == 0 {
            (Phase::Up, armed && fire_held)
        } else {
            (Phase::Raising { left, armed }, false)
        }
    }

    /// How the rifle is drawn now; `sprinting` tells a sprint-lowered rifle from a low-ready one.
    #[must_use]
    pub fn pose(&self, sprinting: bool) -> CarryPose {
        match self.phase {
            Phase::Up => CarryPose::Shouldered,
            Phase::Lowering { .. } => CarryPose::Lowering,
            Phase::Down if sprinting => CarryPose::SprintLow,
            Phase::Down => CarryPose::LowReady,
            Phase::Raising { .. } => CarryPose::Raising,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TUNING: CarryTuning = CarryTuning {
        lower_ticks: 2,
        raise_ticks: 3,
    };

    fn at(chosen: Chosen, phase: Phase) -> RifleCarry {
        RifleCarry { chosen, phase }
    }

    fn low_ready() -> RifleCarry {
        at(Chosen::LowReady, Phase::Down)
    }

    fn idle() -> CarryInput {
        CarryInput::default()
    }

    fn press() -> CarryInput {
        CarryInput {
            fire_pressed: true,
            fire_held: true,
            ..idle()
        }
    }

    fn held() -> CarryInput {
        CarryInput {
            fire_held: true,
            ..idle()
        }
    }

    fn sprint() -> CarryInput {
        CarryInput {
            sprinting: true,
            ..idle()
        }
    }

    fn request(request: CarryRequest) -> CarryInput {
        CarryInput {
            request: Some(request),
            ..idle()
        }
    }

    fn run(
        carry: &mut RifleCarry,
        tuning: &CarryTuning,
        inputs: &[CarryInput],
    ) -> Vec<CarryOutcome> {
        inputs
            .iter()
            .map(|input| carry.step(input, tuning))
            .collect()
    }

    fn may_fire(outcomes: &[CarryOutcome]) -> Vec<bool> {
        outcomes.iter().map(|outcome| outcome.may_fire).collect()
    }

    fn pulls(outcomes: &[CarryOutcome]) -> Vec<bool> {
        outcomes
            .iter()
            .map(|outcome| outcome.release_pull)
            .collect()
    }

    #[test]
    fn a_held_pull_at_low_ready_fires_on_the_raise_tick_and_not_before() {
        let mut carry = low_ready();

        let outcomes = run(
            &mut carry,
            &TUNING,
            &[press(), held(), held(), held(), held()],
        );

        assert_eq!(may_fire(&outcomes), [false, false, false, true, true]);
        assert_eq!(pulls(&outcomes), [false, false, false, true, false]);
        assert_eq!(carry.chosen(), Chosen::Shouldered);
    }

    #[test]
    fn a_tap_released_before_the_raise_ends_raises_and_fires_nothing() {
        let mut carry = low_ready();

        let outcomes = run(
            &mut carry,
            &TUNING,
            &[press(), idle(), idle(), idle(), idle()],
        );

        assert_eq!(may_fire(&outcomes), [false, false, false, true, true]);
        assert_eq!(pulls(&outcomes), [false; 5]);
        assert_eq!(carry.chosen(), Chosen::Shouldered);
        assert_eq!(carry.phase(), Phase::Up);
    }

    #[test]
    fn a_pull_released_on_the_raise_tick_itself_releases_nothing() {
        let mut carry = low_ready();

        let outcomes = run(&mut carry, &TUNING, &[press(), held(), held(), idle()]);

        assert_eq!(pulls(&outcomes), [false; 4]);
        assert!(outcomes[3].may_fire);
    }

    #[test]
    fn a_raise_by_fire_stays_shouldered_until_the_next_toggle() {
        let mut carry = low_ready();
        run(&mut carry, &TUNING, &[press(), idle(), idle(), idle()]);

        let waited = run(&mut carry, &TUNING, &[idle(); 10]);

        assert!(waited.iter().all(|outcome| outcome.may_fire));
        assert_eq!(carry.phase(), Phase::Up);

        let toggled = run(
            &mut carry,
            &TUNING,
            &[request(CarryRequest::Toggle), idle(), idle()],
        );

        assert_eq!(may_fire(&toggled), [false, false, false]);
        assert_eq!(carry.chosen(), Chosen::LowReady);
        assert_eq!(carry.phase(), Phase::Down);
    }

    #[test]
    fn aiming_at_low_ready_raises_and_stays_up() {
        let mut carry = low_ready();
        let aim = CarryInput {
            aiming: true,
            ..idle()
        };

        let outcomes = run(&mut carry, &TUNING, &[aim, aim, aim, aim]);

        assert_eq!(may_fire(&outcomes), [false, false, false, true]);
        assert_eq!(pulls(&outcomes), [false; 4]);
        assert_eq!(carry.chosen(), Chosen::Shouldered);

        let after = run(&mut carry, &TUNING, &[idle(), idle()]);

        assert_eq!(may_fire(&after), [true, true]);
        assert_eq!(carry.phase(), Phase::Up);
    }

    #[test]
    fn sprinting_lowers_and_never_fires() {
        let mut carry = RifleCarry::default();
        let sprint_pull = CarryInput {
            fire_pressed: true,
            fire_held: true,
            ..sprint()
        };

        let outcomes = run(
            &mut carry,
            &TUNING,
            &[sprint(), sprint_pull, sprint_pull, sprint_pull],
        );

        assert_eq!(may_fire(&outcomes), [false; 4]);
        assert_eq!(pulls(&outcomes), [false; 4]);
        assert_eq!(carry.phase(), Phase::Down);
        assert_eq!(carry.chosen(), Chosen::Shouldered);
    }

    #[test]
    fn a_sprint_lowers_over_the_lower_ticks() {
        let mut carry = RifleCarry::default();

        run(&mut carry, &TUNING, &[sprint()]);
        assert_eq!(carry.phase(), Phase::Lowering { left: 2 });

        run(&mut carry, &TUNING, &[sprint()]);
        assert_eq!(carry.phase(), Phase::Lowering { left: 1 });

        run(&mut carry, &TUNING, &[sprint()]);
        assert_eq!(carry.phase(), Phase::Down);
    }

    #[test]
    fn a_fire_press_or_aiming_at_low_ready_while_sprinting_changes_nothing() {
        let sprint_press = CarryInput {
            fire_pressed: true,
            fire_held: true,
            ..sprint()
        };
        let sprint_aim = CarryInput {
            aiming: true,
            ..sprint()
        };

        for input in [sprint_press, sprint_aim] {
            let mut carry = low_ready();

            run(&mut carry, &TUNING, &[input, input]);

            assert_eq!(carry, low_ready(), "{input:?}");
        }
    }

    #[test]
    fn after_a_sprint_may_fire_waits_the_raise_ticks() {
        let mut carry = at(Chosen::Shouldered, Phase::Down);

        let outcomes = run(
            &mut carry,
            &TUNING,
            &[idle(), held(), held(), held(), held()],
        );

        assert_eq!(may_fire(&outcomes), [false, false, false, true, true]);
        assert_eq!(pulls(&outcomes), [false; 5]);
        assert_eq!(carry.phase(), Phase::Up);
    }

    #[test]
    fn a_raise_starts_with_the_full_raise_ticks() {
        let mut carry = at(Chosen::Shouldered, Phase::Lowering { left: 1 });

        run(&mut carry, &TUNING, &[idle()]);

        assert_eq!(
            carry.phase(),
            Phase::Raising {
                left: TUNING.raise_ticks,
                armed: false
            }
        );
    }

    #[test]
    fn a_toggle_mid_sprint_ends_the_sprint_in_the_new_carry() {
        let mut carry = RifleCarry::default();
        run(&mut carry, &TUNING, &[sprint(), sprint()]);
        let toggle_sprinting = CarryInput {
            request: Some(CarryRequest::Toggle),
            ..sprint()
        };

        run(&mut carry, &TUNING, &[toggle_sprinting, sprint()]);
        let stopped = run(&mut carry, &TUNING, &[idle(), idle(), idle(), idle()]);

        assert_eq!(carry.chosen(), Chosen::LowReady);
        assert_eq!(carry.phase(), Phase::Down);
        assert_eq!(may_fire(&stopped), [false; 4]);
    }

    #[test]
    fn a_toggle_mid_sprint_back_to_shouldered_raises_when_the_sprint_ends() {
        let mut carry = low_ready();
        let toggle_sprinting = CarryInput {
            request: Some(CarryRequest::Toggle),
            ..sprint()
        };

        run(&mut carry, &TUNING, &[toggle_sprinting, sprint()]);
        let stopped = run(&mut carry, &TUNING, &[idle(), idle(), idle(), idle()]);

        assert_eq!(carry.chosen(), Chosen::Shouldered);
        assert_eq!(may_fire(&stopped), [false, false, false, true]);
    }

    #[test]
    fn a_lower_request_goes_to_low_ready_and_a_raise_request_back() {
        let mut carry = RifleCarry::default();

        run(
            &mut carry,
            &TUNING,
            &[request(CarryRequest::Lower), idle(), idle()],
        );

        assert_eq!(carry.chosen(), Chosen::LowReady);
        assert_eq!(carry.phase(), Phase::Down);

        let raised = run(
            &mut carry,
            &TUNING,
            &[request(CarryRequest::Raise), idle(), idle(), idle()],
        );

        assert_eq!(carry.chosen(), Chosen::Shouldered);
        assert_eq!(may_fire(&raised), [false, false, false, true]);
    }

    #[test]
    fn a_lower_request_at_low_ready_and_a_raise_request_at_shouldered_change_nothing() {
        let mut lowered = low_ready();
        let mut up = RifleCarry::default();

        run(&mut lowered, &TUNING, &[request(CarryRequest::Lower)]);
        let outcome = up.step(&request(CarryRequest::Raise), &TUNING);

        assert_eq!(lowered, low_ready());
        assert_eq!(up, RifleCarry::default());
        assert!(outcome.may_fire);
    }

    #[test]
    fn zero_raise_ticks_raise_at_once() {
        let tuning = CarryTuning {
            lower_ticks: 2,
            raise_ticks: 0,
        };
        let mut carry = low_ready();

        let outcome = carry.step(&press(), &tuning);

        assert!(outcome.may_fire);
        assert!(outcome.release_pull);
        assert_eq!(carry.phase(), Phase::Up);
    }

    #[test]
    fn zero_lower_ticks_go_straight_down() {
        let tuning = CarryTuning {
            lower_ticks: 0,
            raise_ticks: 3,
        };
        let mut carry = RifleCarry::default();

        let outcome = carry.step(&sprint(), &tuning);

        assert!(!outcome.may_fire);
        assert_eq!(carry.phase(), Phase::Down);
    }

    #[test]
    fn sprinting_again_mid_raise_lowers_over_the_lower_ticks() {
        let mut carry = at(Chosen::Shouldered, Phase::Down);
        run(&mut carry, &TUNING, &[idle()]);

        let outcome = carry.step(&sprint(), &TUNING);

        assert!(!outcome.may_fire);
        assert_eq!(carry.phase(), Phase::Lowering { left: 2 });

        let rest = run(&mut carry, &TUNING, &[sprint(), sprint()]);

        assert_eq!(may_fire(&rest), [false, false]);
        assert_eq!(carry.phase(), Phase::Down);
    }

    #[test]
    fn a_raise_cut_by_a_sprint_loses_its_armed_pull() {
        let mut carry = low_ready();
        let sprint_held = CarryInput {
            fire_held: true,
            ..sprint()
        };
        run(&mut carry, &TUNING, &[press(), sprint_held]);
        run(&mut carry, &TUNING, &[sprint_held, sprint_held]);

        let outcomes = run(&mut carry, &TUNING, &[held(), held(), held(), held()]);

        assert_eq!(may_fire(&outcomes), [false, false, false, true]);
        assert_eq!(pulls(&outcomes), [false; 4]);
    }

    #[test]
    fn a_press_while_lowering_at_low_ready_raises_a_full_raise_and_fires_at_its_end() {
        let mut carry = at(Chosen::LowReady, Phase::Lowering { left: 1 });

        let outcomes = run(&mut carry, &TUNING, &[press(), held(), held(), held()]);

        assert_eq!(may_fire(&outcomes), [false, false, false, true]);
        assert_eq!(pulls(&outcomes), [false, false, false, true]);
    }

    #[test]
    fn aiming_with_fire_held_but_not_pressed_raises_without_releasing_the_pull() {
        let mut carry = low_ready();
        let aim_held = CarryInput {
            aiming: true,
            fire_held: true,
            ..idle()
        };

        let outcomes = run(&mut carry, &TUNING, &[aim_held; 4]);

        assert_eq!(may_fire(&outcomes), [false, false, false, true]);
        assert_eq!(pulls(&outcomes), [false; 4]);
        assert_eq!(carry.chosen(), Chosen::Shouldered);
    }

    #[test]
    fn a_fire_press_during_a_raise_arms_it() {
        let mut carry = at(Chosen::Shouldered, Phase::Down);

        let outcomes = run(&mut carry, &TUNING, &[idle(), idle(), press(), held()]);

        assert_eq!(may_fire(&outcomes), [false, false, false, true]);
        assert_eq!(pulls(&outcomes), [false, false, false, true]);
    }

    #[test]
    fn the_same_inputs_give_the_same_phase_every_tick() {
        let inputs = [
            request(CarryRequest::Lower),
            idle(),
            idle(),
            press(),
            held(),
            held(),
            held(),
            held(),
            sprint(),
            sprint(),
            sprint(),
            idle(),
            held(),
            held(),
            held(),
        ];
        let raising = |left, armed| Phase::Raising { left, armed };
        let mut carry = RifleCarry::default();

        let trace: Vec<(Phase, bool)> = inputs
            .iter()
            .map(|input| {
                let outcome = carry.step(input, &TUNING);
                (carry.phase(), outcome.release_pull)
            })
            .collect();

        assert_eq!(
            trace,
            [
                (Phase::Lowering { left: 2 }, false),
                (Phase::Lowering { left: 1 }, false),
                (Phase::Down, false),
                (raising(3, true), false),
                (raising(2, true), false),
                (raising(1, true), false),
                (Phase::Up, true),
                (Phase::Up, false),
                (Phase::Lowering { left: 2 }, false),
                (Phase::Lowering { left: 1 }, false),
                (Phase::Down, false),
                (raising(3, false), false),
                (raising(2, false), false),
                (raising(1, false), false),
                (Phase::Up, false),
            ]
        );
    }

    #[test]
    fn the_pose_follows_the_phase_and_the_sprint() {
        let raising = Phase::Raising {
            left: 1,
            armed: false,
        };
        let lowering = Phase::Lowering { left: 1 };
        let rows = [
            (
                at(Chosen::Shouldered, Phase::Up),
                false,
                CarryPose::Shouldered,
            ),
            (at(Chosen::Shouldered, lowering), true, CarryPose::Lowering),
            (at(Chosen::Shouldered, lowering), false, CarryPose::Lowering),
            (
                at(Chosen::LowReady, Phase::Down),
                false,
                CarryPose::LowReady,
            ),
            (
                at(Chosen::LowReady, Phase::Down),
                true,
                CarryPose::SprintLow,
            ),
            (
                at(Chosen::Shouldered, Phase::Down),
                true,
                CarryPose::SprintLow,
            ),
            (at(Chosen::Shouldered, raising), false, CarryPose::Raising),
            (at(Chosen::Shouldered, raising), true, CarryPose::Raising),
        ];

        for (carry, sprinting, expected) in rows {
            assert_eq!(
                carry.pose(sprinting),
                expected,
                "{carry:?}, sprinting {sprinting}"
            );
        }
    }

    fn any_input() -> impl Strategy<Value = CarryInput> {
        (
            proptest::option::of(prop_oneof![
                Just(CarryRequest::Toggle),
                Just(CarryRequest::Lower),
                Just(CarryRequest::Raise),
            ]),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_map(
                |(request, fire_pressed, fire_held, aiming, sprinting)| CarryInput {
                    request,
                    fire_pressed,
                    fire_held,
                    aiming,
                    sprinting,
                },
            )
    }

    proptest! {
        #[test]
        fn may_fire_only_in_up(
            lower_ticks in 0u32..5,
            raise_ticks in 0u32..5,
            inputs in proptest::collection::vec(any_input(), 0..80),
        ) {
            let tuning = CarryTuning { lower_ticks, raise_ticks };
            let mut carry = RifleCarry::default();
            let mut ticks_since_down = u32::MAX / 2;

            for input in inputs {
                let before = carry.phase();
                let outcome = carry.step(&input, &tuning);
                ticks_since_down = if matches!(carry.phase(), Phase::Down | Phase::Lowering { .. }) {
                    0
                } else {
                    ticks_since_down + 1
                };

                prop_assert_eq!(outcome.may_fire, carry.phase() == Phase::Up);
                prop_assert!(!outcome.release_pull || outcome.may_fire);
                prop_assert!(!outcome.release_pull || before != Phase::Up);
                prop_assert!(!outcome.release_pull || input.fire_held);
                prop_assert!(!input.sprinting || !outcome.may_fire, "a sprint never fires");
                prop_assert!(
                    !outcome.may_fire || before == Phase::Up || ticks_since_down > raise_ticks,
                    "a raise needs its ticks after a lowering"
                );
            }
        }
    }
}

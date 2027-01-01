//! The player on a ladder: getting on, climbing and leaving it.
//!
//! While on a ladder the player's move is the climb's: each tick the sim picks the next point of
//! the ladder's path ([`Ladder::heading`]) and sets the velocity that lands on it, and the
//! engine's own collision does the blocking. The move keys mean up, hold or down; the look
//! deltas still turn the view.

use glam::Vec3;
use moho_physics::{CharacterCommand, CharacterEffect, MoveSettings, first_person_view};
use searchlight_rules::prelude::*;

use super::{CAPSULE_RADIUS, SearchlightSim, feet_of};
use crate::input::SearchlightCommand;
use crate::ladder::{ACROSS_WITHIN, EDGE_CLEARANCE, Ladder, Want};

/// Ticks getting on may make no progress before the player lets go: something the check before
/// it cannot see is in the way.
const GIVE_UP_TICKS: u8 = 15;
/// The share of the most a tick could move that a tick must gain on the rung to count as
/// progress, so a slow player is judged against its own pace.
const PROGRESS_SHARE: f32 = 0.5;
/// How close to the rung, or to the landing, counts as there, in metres.
const THERE: f32 = 1e-3;
/// How close, level, to the landing a climber stepping off the top must be to leave, in metres.
const AT_THE_LANDING: f32 = 0.02;
/// How far from a ladder's end height the feet may be to count as at that end, in metres.
const END_HEIGHT: f32 = 0.1;
/// The heights above the feet, in metres, the way to the rung is swept at: shin, waist and head.
const SWEEP_HEIGHTS: [f32; 3] = [0.5, 0.9, 1.5];
/// How much narrower than the hull the sweeping ball is, so it clears the floor and the rungs.
const SWEEP_SLIM: f32 = 0.05;

/// The ladder the player is on and what the player is doing on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct OnLadder {
    /// The ladder's place in the level's marker order.
    ladder: u16,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    /// Moving to the rung, with the move keys ignored.
    GettingOn {
        /// Whether the player began at the top, which keeps a held forward from stepping back off.
        from_top: bool,
        /// Ticks in a row that made no progress.
        stalled: u8,
        /// The distance to the rung after the last tick.
        gap: f32,
    },
    Climbing {
        /// Whether forward has been let go since getting on, so a held one is not a press.
        forward_released: bool,
    },
}

/// `command` without what a climb clears for the tick: sprint, lean, crouch, prone and use, so
/// the press that lets go opens and crouches nothing.
pub(super) fn without_the_keys_of_a_climb(command: &SearchlightCommand) -> SearchlightCommand {
    SearchlightCommand {
        sprint: false,
        lean: None,
        crouch: false,
        prone: false,
        use_pressed: false,
        ..*command
    }
}

impl SearchlightSim {
    /// The ladder the player could get on with a use press now, the same answer the prompt and
    /// the press read.
    ///
    /// The player stands on the ground, settled standing, within the reach of a ladder's bottom
    /// or top at that end's height, looks toward its nearest rung, has a movement speed above 0,
    /// and the way to the rung is clear of level geometry.
    #[must_use]
    pub fn ladder_in_reach(&self) -> Option<u16> {
        if self.ladder.is_some()
            || self.player_body.is_dead()
            || !self.is_standing()
            || !self.player().grounded
            || self.stat(Stat::MovementSpeed) <= 0.0
        {
            return None;
        }
        let state = self.player();
        let feet = feet_of(&self.body, &state);
        let tuning = self.config().ladder;
        let eye = self.leaned_eye(&state);
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        self.origin
            .0
            .ladders
            .iter()
            .enumerate()
            .filter(|(_, ladder)| {
                let at_an_end = [ladder.foot().y, ladder.platform()]
                    .iter()
                    .any(|end| (feet.y - end).abs() <= END_HEIGHT);
                let away = Vec3::new(feet.x - ladder.foot().x, 0.0, feet.z - ladder.foot().z);
                at_an_end
                    && away.length() <= tuning.reach
                    && looks_at(ladder, eye, forward, tuning.view_cos)
                    && self.way_is_clear(ladder, feet)
            })
            .min_by(|(_, a), (_, b)| {
                let distance = |ladder: &Ladder| {
                    Vec3::new(feet.x - ladder.foot().x, 0.0, feet.z - ladder.foot().z).length()
                };
                distance(a).total_cmp(&distance(b))
            })
            .and_then(|(index, _)| u16::try_from(index).ok())
    }

    /// The ladder the player is on, getting on or climbing, if any.
    #[must_use]
    pub fn on_ladder(&self) -> Option<u16> {
        self.ladder.map(|on| on.ladder)
    }

    /// Starts getting on `ladder`, which [`Self::ladder_in_reach`] named.
    pub(super) fn get_on_ladder(&mut self, ladder: u16) {
        let Some(shape) = self.origin.0.ladders.get(usize::from(ladder)) else {
            return;
        };
        let feet = feet_of(&self.body, &self.player());
        let from_top = feet.y > shape.foot().y + shape.height() / 2.0;
        self.ladder = Some(OnLadder {
            ladder,
            phase: Phase::GettingOn {
                from_top,
                stalled: 0,
                gap: f32::MAX,
            },
        });
    }

    /// The player's move for a tick that began on a ladder: the look turns the view, the climb
    /// sets the velocity, and nothing else is read.
    pub(super) fn move_on_ladder(&mut self, command: &SearchlightCommand, dt: f32) {
        self.stance_input
            .hold_keys(command.sprint, command.movement.jump);
        self.leaning_held = false;
        let sheet = self.carry_sheet();
        let speed = sheet.stat(Stat::MovementSpeed);
        let movement = CharacterCommand {
            yaw_delta: command.movement.yaw_delta,
            pitch_delta: command.movement.pitch_delta,
            ..CharacterCommand::default()
        };
        let settings = MoveSettings {
            max_speed: self.move_settings.max_speed * speed,
            ..self.move_settings
        };
        // Leaving stops the character on the spot: the tick it leaves on is carried too.
        let velocity = self.step_ladder(command, speed, dt).unwrap_or(Vec3::ZERO);
        let settings = self.carried(velocity, settings);
        self.stamina.step(
            false,
            sheet.stat(Stat::Stamina),
            dt,
            &sheet.player.stamina_tuning(),
        );
        self.world
            .move_character(self.player, &movement, &settings, dt)
            .expect("the sim never removes the player");
    }

    /// The climb's velocity as the tick's settings and a queued effect: no gravity, friction or
    /// acceleration, so the character's own velocity carries it. When the engine's carry command
    /// lands, its one field replaces this body.
    fn carried(&mut self, velocity: Vec3, settings: MoveSettings) -> MoveSettings {
        self.world
            .queue_effect(self.player, CharacterEffect::SetVelocity(velocity))
            .expect("the sim never removes the player");
        MoveSettings {
            gravity: Some(0.0),
            friction: 0.0,
            ground_accel: 0.0,
            air_accel: 0.0,
            ..settings
        }
    }

    /// Advances the climb by a tick and returns the velocity to move at, or `None` when the
    /// player leaves the ladder on this tick.
    fn step_ladder(&mut self, command: &SearchlightCommand, speed: f32, dt: f32) -> Option<Vec3> {
        let on = self.ladder?;
        let ladder = *self.origin.0.ladders.get(usize::from(on.ladder))?;
        let tuning = self.config().ladder;
        let state = self.player();
        let feet = feet_of(&self.body, &state);
        let forward = command.movement.forward;
        let most = tuning.climb_speed * speed;
        let target = match on.phase {
            Phase::GettingOn {
                from_top,
                stalled,
                gap,
            } => {
                let target = ladder.heading(feet, Want::Hold, &tuning);
                let left = target.distance(feet);
                let stalled = if left < gap - PROGRESS_SHARE * most * dt {
                    0
                } else {
                    stalled + 1
                };
                let phase = if left <= THERE {
                    Phase::Climbing {
                        forward_released: !from_top,
                    }
                } else if stalled >= GIVE_UP_TICKS {
                    return self.leave_ladder();
                } else {
                    Phase::GettingOn {
                        from_top,
                        stalled,
                        gap: left,
                    }
                };
                self.ladder = Some(OnLadder { phase, ..on });
                target
            }
            Phase::Climbing { forward_released } => {
                if command.crouch || command.use_pressed {
                    return self.leave_ladder();
                }
                let released = forward_released || forward <= 0.0;
                let want = match forward {
                    f if f < 0.0 => Want::Down,
                    f if f > 0.0 && released => Want::Up,
                    _ => Want::Hold,
                };
                let landing = ladder.landing_point(feet.y, &tuning);
                let across = want == Want::Up && feet.y >= ladder.platform() - ACROSS_WITHIN;
                let off_the_top = across
                    && Vec3::new(feet.x - landing.x, 0.0, feet.z - landing.z).length()
                        <= AT_THE_LANDING;
                if off_the_top || (want == Want::Down && state.grounded) {
                    return self.leave_ladder();
                }
                self.ladder = Some(OnLadder {
                    phase: Phase::Climbing {
                        forward_released: released,
                    },
                    ..on
                });
                let target = ladder.heading(feet, want, &tuning);
                if across {
                    // A step across at the height the turn was made could meet the platform's
                    // edge, up to 1 cm over the feet; it goes across clear of it.
                    Vec3 {
                        y: target.y.max(ladder.platform() + EDGE_CLEARANCE),
                        ..target
                    }
                } else {
                    target
                }
            }
        };
        let velocity = (target - feet) / dt;
        let length = velocity.length();
        Some(if length > most {
            velocity * (most / length)
        } else {
            velocity
        })
    }

    /// Ends the climb; the caller stops the character.
    fn leave_ladder(&mut self) -> Option<Vec3> {
        self.ladder = None;
        None
    }

    /// Whether a ball the width of the body sweeps, at shin, waist and head height, along each
    /// stretch of the way from `feet` to the ladder's rung without meeting level geometry.
    fn way_is_clear(&self, ladder: &Ladder, feet: Vec3) -> bool {
        let tuning = self.config().ladder;
        let at_the_line = ladder.line_point(feet.y, &tuning);
        let mut way = vec![feet, at_the_line];
        if feet.y > ladder.foot().y + ladder.height() / 2.0 {
            way.push(ladder.line_point(ladder.platform() - tuning.top_rest, &tuning));
        }
        way.windows(2).all(|stretch| {
            let (from, to) = (stretch[0], stretch[1]);
            let distance = from.distance(to);
            distance <= 0.0
                || SWEEP_HEIGHTS.iter().all(|&height| {
                    let lift = Vec3::Y * height;
                    self.world.ball_reach(
                        from + lift,
                        to - from,
                        distance,
                        CAPSULE_RADIUS - SWEEP_SLIM,
                    ) >= distance - THERE
                })
        })
    }
}

/// Whether the nearest point of `ladder`'s rungs to `eye` lies within `view_cos` of the
/// direction `forward` the player looks along.
fn looks_at(ladder: &Ladder, eye: Vec3, forward: Vec3, view_cos: f32) -> bool {
    let foot = ladder.foot();
    let rung = Vec3::new(foot.x, eye.y.clamp(foot.y, ladder.platform()), foot.z);
    (rung - eye)
        .try_normalize()
        .is_some_and(|toward| forward.dot(toward) >= view_cos)
}

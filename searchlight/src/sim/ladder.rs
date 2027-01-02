//! The player on a ladder: getting on, climbing and leaving it.
//!
//! While on a ladder the player's move is the climb's: each tick the sim picks the next point of
//! the ladder's path ([`Ladder::heading`]) and sets the velocity that lands on it, and the
//! engine's own collision does the blocking. The move keys mean up, hold or down; the look
//! deltas still turn the view.

use glam::Vec3;
use moho_core::sim_math::sin_cos;
use moho_physics::{CharacterCommand, MoveSettings, first_person_view};
use searchlight_rules::prelude::*;

use super::{CAPSULE_RADIUS, SearchlightSim, feet_of};
use crate::brain::flat_distance;
use crate::input::{InventoryCommand, SearchlightCommand};
use crate::ladder::{ACROSS_WITHIN, EDGE_CLEARANCE, Ladder, LadderTuning, PUSH_SPEED, Want};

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

impl SearchlightSim {
    /// `command` without what a climb clears for the tick, for the rest of a tick that began on a
    /// ladder: sprint, lean, crouch, prone and use, so the press that lets go opens and crouches
    /// nothing, and everything the hands do with the weapon (fire, reload, check, switch,
    /// low ready, aim, and the inventory's load and hand-reload requests), since a climb takes
    /// both. A magazine load under way stops.
    pub(super) fn without_busy_hands(
        &mut self,
        command: &SearchlightCommand,
    ) -> SearchlightCommand {
        self.stop_loading();
        let inventory = command.inventory.filter(|asked| {
            !matches!(
                asked,
                InventoryCommand::Load { .. } | InventoryCommand::HandReload { .. }
            )
        });
        SearchlightCommand {
            sprint: false,
            lean: None,
            crouch: false,
            prone: false,
            use_pressed: false,
            fire: false,
            fire_held: false,
            reload: false,
            check: false,
            switch: None,
            low_ready: None,
            aiming: false,
            inventory,
            ..*command
        }
    }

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
        let ladders = &self.origin.0.ladders;
        if ladders.is_empty() {
            return None;
        }
        let state = self.player();
        let feet = feet_of(&self.body, &state);
        let tuning = self.config().ladder;
        let eye = self.leaned_eye(&state);
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        ladders
            .iter()
            .enumerate()
            .filter_map(|(index, ladder)| {
                let at_an_end = [ladder.foot().y, ladder.platform()]
                    .iter()
                    .any(|end| (feet.y - end).abs() <= END_HEIGHT);
                let away = flat_distance(feet, ladder.foot());
                (at_an_end
                    && away <= tuning.reach
                    && looks_at(ladder, eye, forward, tuning.view_cos)
                    && self.way_is_clear(ladder, feet, &tuning))
                .then_some((index, away))
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(index, _)| u16::try_from(index).expect("an arena has fewer than 65536 ladders"))
    }

    /// The ladder the player is on, getting on or climbing, if any.
    #[must_use]
    pub fn on_ladder(&self) -> Option<u16> {
        self.ladder.map(|on| on.ladder)
    }

    /// Starts getting on `ladder`, which [`Self::ladder_in_reach`] named.
    pub(super) fn get_on_ladder(&mut self, ladder: u16) {
        let shape = self
            .origin
            .0
            .ladders
            .get(usize::from(ladder))
            .expect("`ladder_in_reach` names a ladder of the arena");
        let feet = feet_of(&self.body, &self.player());
        let from_top = shape.is_upper_half(feet.y);
        self.put_away();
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
    /// is the carried velocity, and nothing else is read.
    pub(super) fn move_on_ladder(&mut self, command: &SearchlightCommand, dt: f32) {
        let pushed = command.movement.jump && !self.stance_input.jump_held;
        self.stance_input
            .hold_keys(command.sprint, command.movement.jump);
        self.leaning_held = false;
        let sheet = self.carry_sheet();
        let speed = sheet.stat(Stat::MovementSpeed);
        // Leaving stops the character on the spot: the tick it leaves on is carried too.
        let velocity = self
            .step_ladder(command, speed, pushed, dt)
            .unwrap_or(Vec3::ZERO);
        let movement = CharacterCommand {
            yaw_delta: command.movement.yaw_delta,
            pitch_delta: command.movement.pitch_delta,
            carry: Some(velocity),
            ..CharacterCommand::default()
        };
        let settings = MoveSettings {
            max_speed: self.move_settings.max_speed * speed,
            ..self.move_settings
        };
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

    /// Advances the climb by a tick and returns the velocity to move at, or `None` when the
    /// player leaves the ladder on this tick. A `pushed` Space, fresh this tick, leaves at
    /// [`PUSH_SPEED`] level along the view.
    fn step_ladder(
        &mut self,
        command: &SearchlightCommand,
        speed: f32,
        pushed: bool,
        dt: f32,
    ) -> Option<Vec3> {
        let on = self.ladder?;
        let ladder = *self
            .origin
            .0
            .ladders
            .get(usize::from(on.ladder))
            .expect("`get_on_ladder` set a ladder of the arena");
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
                if pushed {
                    self.ladder = None;
                    let (sin, cos) = sin_cos(state.yaw);
                    return Some(Vec3::new(sin, 0.0, cos) * PUSH_SPEED);
                }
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
                let off_the_top = across && flat_distance(feet, landing) <= AT_THE_LANDING;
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
    fn way_is_clear(&self, ladder: &Ladder, feet: Vec3, tuning: &LadderTuning) -> bool {
        let at_the_line = ladder.line_point(feet.y, tuning);
        let clear = |from: Vec3, to: Vec3| {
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
        };
        clear(feet, at_the_line)
            && (!ladder.is_upper_half(feet.y)
                || clear(
                    at_the_line,
                    ladder.line_point(ladder.platform() - tuning.top_rest, tuning),
                ))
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

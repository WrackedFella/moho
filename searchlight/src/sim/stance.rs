//! The player's stance and lean: the keys that choose a stance, the stance legs, and how far a
//! lean may go beside a wall.

#[cfg(test)]
mod crouch_tests;
#[cfg(test)]
mod lean_corner_tests;
#[cfg(test)]
mod lean_tests;
#[cfg(test)]
mod posed_tests;
#[cfg(test)]
mod prone_tests;
#[cfg(test)]
mod stance_lean_tests;

use glam::{Quat, Vec3};
use moho_core::sim_math::sin_cos;
use moho_physics::{CharacterCommand, CharacterState};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use super::SearchlightSim;
use super::hit_volumes::lean_pivot;
use crate::input::SearchlightCommand;
use crate::lean::lean_offset;
use crate::shot::{ShotRay, resolve_shot};

/// How far past a full lean the reach rays go, in metres, so the eye and the near plane stay
/// off a wall.
const LEAN_CLEARANCE: f32 = 0.15;
/// How far a leaned body part stays from the near face of a wall it must not cross, in metres,
/// and how far past its full-lean point its reach ray goes.
const PART_CLEARANCE: f32 = 0.02;
/// The most a wall's far face may lie past its near face, in metres, for the wall to count as
/// thin cover that a leaned body part must not cross.
const THIN_WALL_MAX: f32 = 0.3;
/// How much shorter than `THIN_WALL_MAX` the thickness ray is, in metres, so a thick wall's near
/// face, seen from inside, is not counted as a far face.
const THIN_RAY_MARGIN: f32 = 1e-3;
/// The most space between the points cast across a body part's outer face, in metres, in height
/// and depth.
const SAMPLE_SPACING: f32 = 0.04;

/// The engine's stance for the stance the rules want.
pub(super) fn engine_stance(stance: Posture) -> moho_physics::Stance {
    match stance {
        Posture::Standing => moho_physics::Stance::Stand,
        Posture::Crouched => moho_physics::Stance::Crouch,
        Posture::Prone => moho_physics::Stance::Prone,
    }
}

/// The rules' stance for the engine's.
pub(super) fn posture(stance: moho_physics::Stance) -> Posture {
    match stance {
        moho_physics::Stance::Stand => Posture::Standing,
        moho_physics::Stance::Crouch => Posture::Crouched,
        moho_physics::Stance::Prone => Posture::Prone,
    }
}

/// The stance the player wants and the key state that turns presses into it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct StanceInput {
    pub(super) intent: StanceIntent,
    /// Whether the last tick's command held sprint, so a press can be told from a hold.
    pub(super) sprint_held: bool,
    /// Whether the last tick's command held jump, so a press can be told from a hold.
    pub(super) jump_held: bool,
    /// Whether a jump held since it was withheld is still held; it stays withheld until released
    /// so a key held through a stand-up does not jump once standing.
    jump_withheld: bool,
}

impl StanceInput {
    /// The command the engine gets: `command.movement` with the stance the player now wants,
    /// and with jump withheld while the player is not `standing` and wants to be (a jump from a
    /// crouch stands the player up instead).
    ///
    /// Crouch presses and the jump and sprint press edges (held this tick and not the last)
    /// update the intent first.
    pub(super) fn command(
        &mut self,
        command: &SearchlightCommand,
        standing: bool,
    ) -> CharacterCommand {
        let mut intent = self.intent;
        if command.crouch {
            intent = intent.press(StanceKey::Crouch);
        }
        if command.prone {
            intent = intent.press(StanceKey::Prone);
        }
        if command.movement.jump && !self.jump_held {
            intent = intent.press(StanceKey::Jump);
        }
        if command.sprint && !self.sprint_held {
            intent = intent.press(StanceKey::Sprint);
        }
        self.sprint_held = command.sprint;
        self.jump_held = command.movement.jump;
        self.intent = intent;
        let upright = intent.wants() == Posture::Standing && standing;
        if !command.movement.jump {
            self.jump_withheld = false;
        } else if !upright {
            self.jump_withheld = true;
        }
        CharacterCommand {
            jump: command.movement.jump && !self.jump_withheld,
            stance: engine_stance(intent.wants()),
            ..command.movement
        }
    }

    /// Drops the intent the engine did not take: the body was in `before` at the start of the
    /// tick and its stance is `after` at the end. A leg that was still running, or a prone leg the
    /// engine defers while the body is in the air, is waited out, not judged.
    pub(super) fn refuse(&mut self, before: &moho_physics::CharacterState, after: Posture) {
        let (from, stance) = (posture(before.from), posture(before.stance));
        if !self.intent.awaits_leg(from, stance)
            && !self.intent.awaits_ground(stance, before.grounded)
        {
            self.intent = refused(self.intent, stance, after);
        }
    }

    /// Records the sprint and jump levels of a tick that read no stance keys (the player is
    /// dead), so a key held through it is not a press afterwards.
    pub(super) fn hold_keys(&mut self, sprint: bool, jump: bool) {
        self.sprint_held = sprint;
        self.jump_held = jump;
    }
}

impl SearchlightSim {
    /// Blends the lean toward `want`, held short of any wall beside the player.
    pub(super) fn step_lean(&mut self, want: Option<LeanSide>, dt: f32) {
        let reach = if want.is_none() && self.lean.amount() == 0.0 {
            LeanReach::FULL
        } else {
            self.lean_reach(want)
        };
        let lean = self.lean.step(want, reach, dt, &self.lean_tuning);
        if lean != self.lean {
            self.lean = lean;
            // Rays after this, this tick's shots included, meet the new lean.
            self.apply_player_volumes();
        }
    }

    /// Whether the body is settled standing: no stance leg is running.
    pub fn is_standing(&self) -> bool {
        let state = self.player();
        state.stance == moho_physics::Stance::Stand && state.from == moho_physics::Stance::Stand
    }

    /// The stature of `stance`. Mirrors the engine: a body without a prone stature crouches in
    /// it, and one without a crouched stature stands in both.
    pub(super) fn stature(&self, stance: moho_physics::Stance) -> &moho_physics::Stature {
        let body = &self.body;
        match stance {
            moho_physics::Stance::Stand => &body.standing,
            moho_physics::Stance::Crouch => body.crouched.as_ref().unwrap_or(&body.standing),
            moho_physics::Stance::Prone => body
                .prone
                .as_ref()
                .or(body.crouched.as_ref())
                .unwrap_or(&body.standing),
        }
    }

    /// The height of the centre of the hull `stance` uses above the feet. Mirrors the engine: a
    /// lying hull is centred at its radius, any other at half its length.
    pub(super) fn hull_centre_height(&self, stance: moho_physics::Stance) -> f32 {
        let lying = stance == moho_physics::Stance::Prone && self.body.prone.is_some();
        let hull = self.stature(stance).hull;
        if lying {
            hull.radius
        } else {
            hull.length / 2.0
        }
    }

    /// How far along its leg the player's stance is, in `[0, 1]`. Mirrors the engine's eye blend:
    /// a prone leg takes `prone_ticks`, any other `crouch_ticks`, and no leg or no ticks is done.
    pub(super) fn leg_fraction(&self) -> f32 {
        let state = self.player();
        let ticks = if state.from == moho_physics::Stance::Prone
            || state.stance == moho_physics::Stance::Prone
        {
            self.move_settings.prone_ticks
        } else {
            self.move_settings.crouch_ticks
        };
        if ticks == 0 || state.from == state.stance {
            1.0
        } else {
            f32::from(state.progress) / f32::from(ticks)
        }
    }

    /// The yaw turn in radians the player's body takes in a tick of `dt` seconds out of
    /// `yaw_delta`: capped at the prone turn rate while prone, in a prone leg, or settled crouched
    /// and wanting prone (the prone leg starts on this tick, before the body shows it).
    pub(super) fn capped_turn(&self, yaw_delta: f32, dt: f32) -> f32 {
        self.capped_by(self.stance_input.intent, yaw_delta, dt)
    }

    /// [`Self::capped_turn`] as the next tick will have it once `next`, the command not yet
    /// ticked, has been read: its stance presses count.
    pub fn previewed_turn(&self, yaw_delta: f32, dt: f32, next: &SearchlightCommand) -> f32 {
        let mut input = self.stance_input;
        input.command(next, self.is_standing());
        self.capped_by(input.intent, yaw_delta, dt)
    }

    fn capped_by(&self, intent: StanceIntent, yaw_delta: f32, dt: f32) -> f32 {
        let state = self.player();
        let (from, stance) = (posture(state.from), posture(state.stance));
        let settled_crouched = from == Posture::Crouched && stance == Posture::Crouched;
        let to = if settled_crouched
            && intent.wants() == Posture::Prone
            && !intent.awaits_ground(stance, state.grounded)
        {
            Posture::Prone
        } else {
            stance
        };
        cap_turn(yaw_delta, from, to, dt, &self.stance_tuning)
    }

    /// The lean tuning the view reads now: the shift and roll of the stance the body is in,
    /// blended by the leg fraction through a stance leg.
    pub fn lean_view_tuning(&self) -> LeanTuning {
        let (from, to, fraction) = self.stance_leg();
        self.lean_tuning.view_in(from, to, fraction)
    }

    /// The lean tuning the player's volumes read now, blended like [`Self::lean_view_tuning`].
    pub(super) fn lean_body_tuning(&self) -> LeanTuning {
        let (from, to, fraction) = self.stance_leg();
        self.lean_tuning.body_in(from, to, fraction)
    }

    /// The stance leg the player is in: where it started, where it heads and how far along it is.
    pub(super) fn stance_leg(&self) -> (Posture, Posture, f32) {
        let state = self.player();
        (
            posture(state.from),
            posture(state.stance),
            self.leg_fraction(),
        )
    }

    /// How much of a full lean each side has room for: the less of one level ray per side out of
    /// the upright eye and, for the side leaned toward or held, the room for the body's corners.
    /// A side neither wanted nor held reads the eye's room alone.
    fn lean_reach(&self, want: Option<LeanSide>) -> LeanReach {
        let state = self.player();
        let eye = state.eye_position();
        let shift = self.lean_view_tuning().shift;
        let room = |direction: Vec3| {
            let strike = resolve_shot(
                &self.world,
                ShotRay {
                    origin: eye,
                    direction,
                    range: shift + LEAN_CLEARANCE,
                    ignore: Some(self.player),
                },
            );
            match strike {
                Some(strike) if shift > 0.0 => {
                    ((strike.distance - LEAN_CLEARANCE) / shift).clamp(0.0, 1.0)
                }
                _ => 1.0,
            }
        };
        let right = lean_offset(state.yaw, 1.0);
        let held = self.lean.side();
        let body_room = |side: LeanSide| {
            if want == Some(side) || held == Some(side) {
                self.body_room(side, right)
            } else {
                1.0
            }
        };
        LeanReach {
            left: room(-right).min(body_room(LeanSide::Left)),
            right: room(right).min(body_room(LeanSide::Right)),
        }
    }

    /// How much of a full lean toward `side` the head, torso and that side's arm have room for
    /// before a corner comes out the far side of a wall. `right` is the player's right in the
    /// world.
    ///
    /// A grid of points across each part's outer face, at most `SAMPLE_SPACING` apart in height
    /// and depth with the face's edges included, is cast to level from the centre line at each
    /// point's fully leaned height and depth. A thin wall met there stops the point short of its
    /// near face; a thick wall is left to the eye ray.
    fn body_room(&self, side: LeanSide, right: Vec3) -> f32 {
        let state = self.player();
        let (toward, arm) = match side {
            LeanSide::Left => (-right, BodyPart::LeftArm),
            LeanSide::Right => (right, BodyPart::RightArm),
        };
        let body_out = side.outward();
        let forward = Vec3::Y.cross(right);
        let posed = self.posed_volumes();
        let (hip, head_rise) = lean_pivot(&posed);
        let body_tuning = self.lean_body_tuning();
        let upper = leaned_parts(Lean::full(side), &body_tuning, head_rise)[0];
        let parts = [BodyPart::Head, BodyPart::Torso, arm];

        // Points per axis across a face edge `length` long, ends included.
        let across = |length: f32| (length / SAMPLE_SPACING).ceil().max(1.0) as usize;
        let mut samples = Vec::new();
        for part in parts {
            let volume = posed[part.index()];
            let half = volume.half_extents;
            let (rows, columns) = (across(2.0 * half.y), across(2.0 * half.z));
            for row in 0..=rows {
                for column in 0..=columns {
                    let local = Vec3::new(
                        body_out.x * half.x,
                        half.y * (2.0 * row as f32 / rows as f32 - 1.0),
                        half.z * (2.0 * column as f32 / columns as f32 - 1.0),
                    );
                    let point = volume.offset + volume.rotation * local - hip;
                    let moved = upper.apply(point, Quat::IDENTITY).0 + hip;
                    let origin = state.position + Vec3::Y * moved.y + forward * moved.z;
                    samples.push(RoomCorner {
                        point,
                        limit: self.sample_limit(origin, toward, moved.dot(body_out)),
                    });
                }
            }
        }
        lean_room(side, &samples, &body_tuning, head_rise)
    }

    /// How far toward `toward` from `origin` (on the centre line, at a sample's height and
    /// depth) the sample may go when a full lean would take it `travel` metres out, or `None`
    /// when no thin wall stops it.
    ///
    /// A wall is thin when a ray back out of it, square to the struck face from `THIN_WALL_MAX`
    /// behind it, meets its far face; square, so a wall met at an angle reads its own thickness.
    /// Level boxes are two-sided meshes, so that ray hits a thick wall's faces from inside only
    /// past its range, which stops short of the near face.
    fn sample_limit(&self, origin: Vec3, toward: Vec3, travel: f32) -> Option<f32> {
        let cast = |origin: Vec3, direction: Vec3, range: f32| {
            resolve_shot(
                &self.world,
                ShotRay {
                    origin,
                    direction,
                    range,
                    ignore: Some(self.player),
                },
            )
        };
        let strike = cast(origin, toward, travel + PART_CLEARANCE)?;
        // The struck face's normal, turned to point into the wall.
        let into = if strike.normal.dot(toward) > 0.0 {
            strike.normal
        } else {
            -strike.normal
        };
        let beyond = strike.point + into * THIN_WALL_MAX;
        let thin = cast(beyond, -into, THIN_WALL_MAX - THIN_RAY_MARGIN).is_some();
        thin.then_some(strike.distance - PART_CLEARANCE)
    }

    /// Where the centre of the player's `part` is in the world, with the lean as it stands now.
    pub(super) fn leaned_centre(&self, part: BodyPart) -> Vec3 {
        let state = self.player();
        let (sin, cos) = sin_cos(state.yaw / 2.0);
        let facing = Quat::from_xyzw(0.0, sin, 0.0, cos);
        state.position + facing * self.leaned_volumes[part.index()].offset
    }

    pub(super) fn leaned_eye(&self, state: &CharacterState) -> Vec3 {
        state.eye_position() + lean_offset(state.yaw, self.lean.shift(&self.lean_view_tuning()))
    }

    /// The stance the player's stance keys ask for, as of the last tick: the target, not the
    /// body's current stance.
    pub fn player_stance(&self) -> Posture {
        self.stance_input.intent.wants()
    }

    /// How far the player leans after the last tick.
    pub fn player_lean(&self) -> Lean {
        self.lean
    }

    /// What a full lean looks like and how it blends.
    pub fn lean_tuning(&self) -> &LeanTuning {
        &self.lean_tuning
    }
}

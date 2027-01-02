//! The player's stance and lean: the stance the player wants, the legs of a stance change, and how
//! far a lean may go before a wall.

use glam::{Quat, Vec3};
use moho_core::sim_math::sin_cos;
use moho_physics::{CharacterBody, CharacterCommand, CharacterState};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use super::SearchlightSim;
use super::hit_volumes::lean_pivot;
use crate::fp_body::LowPlace;
use crate::input::SearchlightCommand;
use crate::lean::lean_offset;
use crate::shot::{ShotRay, resolve_shot};
use crate::tuning::{LowStance, SHIPPED_BODY, SHIPPED_ELBOW_REST, low_stance_for};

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

/// Height of the shipped body's capsule centre above its feet when it stands at rest, in
/// metres, skin included. For code with no [`SimConfig`] at hand; the sim itself spawns the
/// configured body.
pub fn stand_height() -> f32 {
    SHIPPED_BODY.centre_above_feet(moho_physics::Stance::Stand)
}

/// The capsule centre of `body` standing at rest on the floor point `floor`.
pub(super) fn standing_centre(body: &CharacterBody, floor: Vec3) -> Vec3 {
    floor + Vec3::Y * body.centre_above_feet(moho_physics::Stance::Stand)
}

/// The world point `state`'s character stands on: its hull centre less the engine's
/// centre-above-feet for the stance it is in (skin included).
pub(crate) fn feet_of(body: &CharacterBody, state: &CharacterState) -> Vec3 {
    state.position - Vec3::Y * body.centre_above_feet(state.stance)
}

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

    /// The stance whose body a frame draws: the lower of the two stances of a change, from its
    /// first tick to its last.
    pub fn drawn_posture(&self) -> Posture {
        let (from, to, _) = self.stance_leg();
        let low = |stance| match stance {
            Posture::Standing => 0,
            Posture::Crouched => 1,
            Posture::Prone => 2,
        };
        if low(from) >= low(to) { from } else { to }
    }

    /// The stance the drawn low body is posed in, `None` while a standing body is drawn.
    pub fn low_stance(&self) -> Option<&'static LowStance> {
        low_stance_for(self.drawn_posture())
    }

    /// Where the low body sits: the place of each end of the stance leg, a standing end having the
    /// rifle at its standing place under the drawn stance's head, blended by the leg fraction.
    /// `None` while a standing body is drawn.
    pub fn low_place(&self) -> Option<LowPlace> {
        let stance = self.low_stance()?;
        let (from, to, fraction) = self.stance_leg();
        let end = |posture| {
            low_stance_for(posture).map_or_else(
                || LowPlace {
                    elbow_rest: SHIPPED_ELBOW_REST,
                    ..LowPlace::at(stance, 0.0)
                },
                |own| LowPlace::at(own, 1.0),
            )
        };
        Some(end(from).lerp(end(to), fraction))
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

    /// How the held body's height is pinned now: `Floor` settled standing, otherwise the head
    /// under the eye plus the lift of the stance, blended by the leg fraction through a leg.
    pub fn vertical_hold(&self) -> VerticalHold {
        let (from, to, fraction) = self.stance_leg();
        vertical_hold(from, to, fraction, &self.held_body_tuning)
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
}
#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use moho_physics::CharacterCommand;

    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{
        DT, arena_with, flat_floor, long_floor, run_until_settled, test_config, world_with,
    };

    #[test]
    fn max_speed_is_the_unleaned_walking_speed_even_while_leaning() {
        let config = test_config(rifle_with(5), vec![]);
        let walking_speed = config.move_settings.max_speed;
        let mut sim = open_sim();

        let at_rest = sim.max_speed();
        hold(&mut sim, &walking(Some(LeanSide::Left)), SETTLE_TICKS);
        let leaning = sim.max_speed();

        assert_eq!(walking_speed, 4.0, "the test tuning walks at 4 m/s");
        assert_eq!(at_rest, walking_speed);
        assert_eq!(leaning, walking_speed);
    }

    #[test]
    fn holding_lean_left_settles_the_eye_0_35_m_left() {
        let mut sim = open_sim();

        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(0.35, 0.0, 0.0)) < 1e-3,
            "left is +X at yaw 0: {offset:?}"
        );
        assert!((sim.player_lean().amount() + 1.0).abs() < 1e-4);
        let roll = sim.player_lean().roll(sim.lean_tuning());
        assert!(
            (roll + 12.0_f32.to_radians()).abs() < 1e-4,
            "rolled toward the left: {roll}"
        );
    }

    #[test]
    fn holding_lean_right_settles_the_eye_0_35_m_right() {
        let mut sim = open_sim();

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(-0.35, 0.0, 0.0)) < 1e-3,
            "right is -X at yaw 0: {offset:?}"
        );
        assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
        let roll = sim.player_lean().roll(sim.lean_tuning());
        assert!(
            (roll - 12.0_f32.to_radians()).abs() < 1e-4,
            "rolled toward the right: {roll}"
        );
    }

    #[test]
    fn a_lean_follows_the_players_facing() {
        let mut sim = open_sim();
        let turn_left = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: FRAC_PI_2,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn_left, DT);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let offset = sim.player_eye() - standing_eye(&sim);
        assert!(
            offset.distance(Vec3::new(0.0, 0.0, 0.35)) < 1e-3,
            "facing +X, right is +Z: {offset:?}"
        );
    }

    #[test]
    fn releasing_the_lean_returns_the_eye_to_standing() {
        let mut sim = open_sim();
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount() + 1.0).abs() < 1e-4,
            "the lean never settled"
        );

        hold(&mut sim, &leaning(None), SETTLE_TICKS);

        assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
        assert_eq!(sim.player_lean().amount(), 0.0);
        assert_eq!(sim.player_lean().roll(sim.lean_tuning()), 0.0);
    }

    #[test]
    fn the_first_lean_tick_moves_the_eye_less_than_a_full_lean() {
        let mut sim = open_sim();

        sim.tick(&leaning(Some(LeanSide::Left)), DT);

        let sideways = sim.player_eye().x - standing_eye(&sim).x;
        assert!(sideways > 0.0, "the eye did not move left: {sideways}");
        assert!(sideways < 0.35 - 0.05, "the lean snapped: {sideways}");
        let amount = sim.player_lean().amount();
        assert!(amount < 0.0 && amount > -1.0, "{amount}");
    }

    #[test]
    fn a_wall_0_15_m_beside_the_capsule_stops_the_lean_short_of_it() {
        const FACE: f32 = 0.45;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let along_x = |near: f32, far: f32| (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0));
        let along_z = |near: f32, far: f32| (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far));
        // Facing +X (yaw a quarter turn) the player's right is +Z and its left is -Z.
        let cases = [
            (LeanSide::Left, 0.0, along_x(FACE, FACE + 1.0)),
            (LeanSide::Right, 0.0, along_x(-FACE - 1.0, -FACE)),
            (LeanSide::Left, FRAC_PI_2, along_z(-FACE - 1.0, -FACE)),
            (LeanSide::Right, FRAC_PI_2, along_z(FACE, FACE + 1.0)),
        ];
        for (side, yaw, wall) in cases {
            let mut sim = SearchlightSim::new(
                world_with(&[floor, wall]),
                Vec3::ZERO,
                &[],
                test_config(rifle_with(5), vec![]),
            );
            let turn = SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: yaw,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            };
            sim.tick(&turn, DT);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let out = sim.player_eye() - standing_eye(&sim);
            let sideways = out.length();
            assert!(
                sideways <= FACE - 0.15 + 1e-3,
                "{side:?} at yaw {yaw}: the eye is {sideways} m out, within 0.15 m of the wall at {FACE}"
            );
            let amount = sim.player_lean().amount().abs();
            assert!(
                amount < 1.0,
                "{side:?} at yaw {yaw}: a full lean against a wall"
            );
            assert!(
                (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
                "{side:?} at yaw {yaw}: the lean should use all the room, got {amount}"
            );
        }
    }

    /// The 5 cm wall of the thin-cover tests: its near face is `THIN_FACE` m from the player's
    /// centre line, so a full lean's eye (0.35 m out) clears it but the arm (about 0.7 m out)
    /// reaches through it.
    const THIN_FACE: f32 = 0.5;
    const THIN_WALL: f32 = 0.05;

    /// A sim on a floor with a 5 cm wall beside the player on `side` when the player faces
    /// `yaw`, the player having turned to face that way.
    fn sim_beside_thin_wall(side: LeanSide, yaw: f32) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let (near, far) = (THIN_FACE, THIN_FACE + THIN_WALL);
        // Facing +X (a quarter turn) the player's right is +Z and its left is -Z.
        let wall = match (side, yaw == 0.0) {
            (LeanSide::Left, true) => (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0)),
            (LeanSide::Right, true) => (Vec3::new(-far, 0.0, -5.0), Vec3::new(-near, 4.0, 5.0)),
            (LeanSide::Left, false) => (Vec3::new(-5.0, 0.0, -far), Vec3::new(5.0, 4.0, -near)),
            (LeanSide::Right, false) => (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far)),
        };
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        sim
    }

    /// The world direction of `side` for a player facing `yaw`.
    fn side_direction(side: LeanSide, yaw: f32) -> Vec3 {
        let left = Quat::from_rotation_y(yaw) * Vec3::X;
        match side {
            LeanSide::Left => left,
            LeanSide::Right => -left,
        }
    }

    #[test]
    fn a_full_lean_toward_a_5_cm_wall_keeps_every_part_short_of_its_near_face() {
        for yaw in [0.0, FRAC_PI_2] {
            for side in [LeanSide::Left, LeanSide::Right] {
                let mut sim = sim_beside_thin_wall(side, yaw);

                hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

                let state = sim.player();
                let (position, facing) = (state.position, Quat::from_rotation_y(state.yaw));
                let toward = side_direction(side, yaw);
                for volume in sim.player_hit_volumes() {
                    for corner in volume_corners(volume) {
                        let out = (facing * corner).dot(toward) + position.dot(toward);
                        assert!(
                            out <= THIN_FACE + 1e-3,
                            "{side:?} at yaw {yaw}: a corner of {:?} is {out} m out, past the \
                             wall's near face at {THIN_FACE}",
                            volume.tag
                        );
                    }
                }
                let amount = sim.player_lean().amount().abs();
                assert!(
                    amount > 0.1 && amount < 1.0,
                    "{side:?} at yaw {yaw}: the lean should be shortened, not gone or full: {amount}"
                );
            }
        }
    }

    /// The eight corners of `volume` in the body frame.
    fn volume_corners(volume: &HitVolume) -> Vec<Vec3> {
        let half = volume.half_extents;
        [-1.0, 1.0]
            .into_iter()
            .flat_map(|sx| {
                [-1.0, 1.0].into_iter().flat_map(move |sy| {
                    [-1.0, 1.0]
                        .into_iter()
                        .map(move |sz| Vec3::new(sx * half.x, sy * half.y, sz * half.z))
                })
            })
            .map(|local| volume.offset + volume.rotation * local)
            .collect()
    }

    #[test]
    fn a_shot_from_behind_a_5_cm_wall_at_the_leaned_arm_strikes_the_wall() {
        for side in [LeanSide::Left, LeanSide::Right] {
            let mut sim = sim_beside_thin_wall(side, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let aim = sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            let toward = side_direction(side, 0.0);

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the wall or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot at the leaned arm from behind the wall"
            );
        }
    }

    /// The volume for `part` among `volumes` in any order.
    fn volume_of_slice(volumes: &[HitVolume], part: BodyPart) -> HitVolume {
        *volumes
            .iter()
            .find(|v| v.tag == SurfaceTag::Player(part).into())
            .expect("the player has a volume for every part")
    }

    #[test]
    fn stepping_away_from_a_thin_wall_lets_the_lean_grow_back_to_full() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let held_short = sim.player_lean().amount();
        let away = SearchlightCommand {
            movement: CharacterCommand {
                right: -1.0,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        hold(&mut sim, &away, 90);

        assert!(
            held_short > 0.1 && held_short < 0.9,
            "the thin wall should hold the lean short first: {held_short}"
        );
        assert!(
            sim.player().position.x > 1.0,
            "the player never stepped away: {:?}",
            sim.player().position
        );
        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the lean should grow back to full: {}",
            sim.player_lean().amount()
        );
    }

    use std::f32::consts::FRAC_PI_4;

    /// A sim on a floor with `wall` beside the player, who has turned `yaw` radians.
    fn sim_with_wall(wall: (Vec3, Vec3), yaw: f32) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);
        sim
    }

    /// Every corner of every leaned volume of `sim`'s player, in the world.
    fn leaned_corners(sim: &SearchlightSim) -> Vec<Vec3> {
        let state = sim.player();
        let facing = Quat::from_rotation_y(state.yaw);
        sim.player_hit_volumes()
            .iter()
            .flat_map(volume_corners)
            .map(|corner| state.position + facing * corner)
            .collect()
    }

    #[test]
    fn a_diagonal_lean_toward_a_thin_wall_keeps_every_part_on_this_side_of_its_near_face() {
        // Facing a diagonal the player's right is (-1, 0, 1) / sqrt 2. The wall's near face is
        // the plane x = -0.424, 0.6 m out along that line and clear of the 0.405 m hull; the
        // wall is 5 cm thick across x.
        const NEAR_X: f32 = -0.424;
        let wall = (
            Vec3::new(NEAR_X - THIN_WALL, 0.0, -5.0),
            Vec3::new(NEAR_X, 4.0, 5.0),
        );
        let mut sim = sim_with_wall(wall, FRAC_PI_4);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        for corner in leaned_corners(&sim) {
            assert!(
                corner.x >= NEAR_X - 1e-3,
                "a corner at {corner:?} is past the near face at x = {NEAR_X}"
            );
        }
        let amount = sim.player_lean().amount();
        assert!(amount > 0.1 && amount < 1.0, "{amount}");
    }

    #[test]
    fn a_lean_toward_a_5_cm_wall_the_arm_would_end_inside_stops_short_of_its_near_face() {
        // The arm's upper outer corners travel 0.706 m on a full lean, so they would end inside
        // this wall, whose far face is 0.73 m out.
        const NEAR: f32 = 0.68;
        for side in [LeanSide::Left, LeanSide::Right] {
            let wall = match side {
                LeanSide::Left => (Vec3::new(NEAR, 0.0, -5.0), Vec3::new(NEAR + 0.05, 4.0, 5.0)),
                LeanSide::Right => (
                    Vec3::new(-NEAR - 0.05, 0.0, -5.0),
                    Vec3::new(-NEAR, 4.0, 5.0),
                ),
            };
            let mut sim = sim_with_wall(wall, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let toward = side_direction(side, 0.0);
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
                );
            }
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_post_stops_short_and_a_shot_from_behind_hits_the_post() {
        // The post is narrower in depth than the gap between the arm's corner rays (z = +-0.1),
        // so rays at the corners alone miss it.
        const NEAR: f32 = 0.52;
        for side in [LeanSide::Left, LeanSide::Right] {
            let post = match side {
                LeanSide::Left => (
                    Vec3::new(NEAR, 0.0, -0.025),
                    Vec3::new(NEAR + 0.05, 4.0, 0.025),
                ),
                LeanSide::Right => (
                    Vec3::new(-NEAR - 0.05, 0.0, -0.025),
                    Vec3::new(-NEAR, 4.0, 0.025),
                ),
            };
            let mut sim = sim_with_wall(post, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let toward = side_direction(side, 0.0);
            let mut aim =
                sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            aim.z = sim.player().position.z;

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the post or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot from behind the post at the leaned arm"
            );
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the post's near face"
                );
            }
        }
    }

    /// The box from `near` to `near + depth` out toward `side`, spanning `ys` and `zs`.
    fn box_toward(
        side: LeanSide,
        near: f32,
        depth: f32,
        ys: (f32, f32),
        zs: (f32, f32),
    ) -> (Vec3, Vec3) {
        match side {
            LeanSide::Left => (
                Vec3::new(near, ys.0, zs.0),
                Vec3::new(near + depth, ys.1, zs.1),
            ),
            LeanSide::Right => (
                Vec3::new(-near - depth, ys.0, zs.0),
                Vec3::new(-near, ys.1, zs.1),
            ),
        }
    }

    #[test]
    fn a_lean_toward_a_20_cm_wall_stops_short_of_its_near_face() {
        // Thinner than THIN_WALL_MAX, so the arm ending inside it must read it as thin.
        const NEAR: f32 = 0.5;
        for side in [LeanSide::Left, LeanSide::Right] {
            let wall = box_toward(side, NEAR, 0.2, (0.0, 4.0), (-5.0, 5.0));
            let mut sim = sim_with_wall(wall, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let toward = side_direction(side, 0.0);
            for corner in leaned_corners(&sim) {
                let out = corner.dot(toward);
                assert!(
                    out <= NEAR + 1e-3,
                    "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
                );
            }
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_post_off_the_arms_centre_depth_stops_short_and_blocks_a_shot() {
        // The post sits between z = 0 and the arm's corners at z = 0.1, where only samples
        // spaced 4 cm or closer land on it.
        const NEAR: f32 = 0.52;
        const SHOT_Z: f32 = 0.07;
        for side in [LeanSide::Left, LeanSide::Right] {
            let post = box_toward(side, NEAR, 0.05, (0.0, 4.0), (0.045, 0.095));
            let mut sim = sim_with_wall(post, 0.0);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            let arm = match side {
                LeanSide::Left => BodyPart::LeftArm,
                LeanSide::Right => BodyPart::RightArm,
            };
            let toward = side_direction(side, 0.0);
            let mut aim =
                sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
            aim.z = sim.player().position.z + SHOT_Z;

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: aim + toward * 1.0,
                    direction: -toward,
                    range: 5.0,
                    ignore: None,
                },
            )
            .expect("the shot meets the post or the arm");

            assert_eq!(
                strike.tag,
                SurfaceTag::World,
                "{side:?}: a shot from behind the post at the leaned arm"
            );
            let amount = sim.player_lean().amount().abs();
            assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
        }
    }

    #[test]
    fn a_lean_toward_a_5_cm_bar_between_sample_rows_stops_short() {
        // A bar 5 cm tall across the arm's height, off the arm's centre row, which only
        // samples spaced 4 cm or closer land on.
        const NEAR: f32 = 0.52;
        let bottom = stand_height() + 0.08;
        for side in [LeanSide::Left, LeanSide::Right] {
            let bar = box_toward(side, NEAR, 0.05, (bottom, bottom + 0.05), (-5.0, 5.0));
            let mut sim = sim_with_wall(bar, 0.0);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let amount = sim.player_lean().amount().abs();
            assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
        }
    }

    #[test]
    fn releasing_a_lean_while_strafing_into_a_thin_wall_keeps_every_part_short() {
        // The lean blends back from the side it is on, so that side is still checked once the
        // lean is released.
        const NEAR: f32 = 0.74;
        let wall = box_toward(LeanSide::Right, NEAR, 0.05, (0.0, 4.0), (-5.0, 5.0));
        let mut sim = sim_with_wall(wall, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let strafe = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            ..leaning(None)
        };
        let toward = side_direction(LeanSide::Right, 0.0);
        let mut deepest = f32::NEG_INFINITY;

        for _ in 0..SETTLE_TICKS {
            sim.tick(&strafe, DT);
            for corner in leaned_corners(&sim) {
                deepest = deepest.max(corner.dot(toward));
            }
        }

        assert!(
            deepest <= NEAR + 1e-3,
            "a corner reached {deepest} m out, past the near face at {NEAR}"
        );
    }

    #[test]
    fn a_low_wall_just_under_the_thin_limit_met_at_an_angle_keeps_the_arm_inside_it() {
        // 29.5 cm thick, below the eye, met turned 0.25 rad: along the turned lean ray it reads
        // over THIN_WALL_MAX, but square to its face it is thin.
        const NEAR: f32 = 0.41;
        const DEPTH: f32 = 0.295;
        let wall = box_toward(LeanSide::Right, NEAR, DEPTH, (0.0, 1.45), (-5.0, 5.0));
        let mut sim = sim_with_wall(wall, 0.25);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let far = -(NEAR + DEPTH);
        for corner in leaned_corners(&sim) {
            assert!(
                corner.x >= far + 1e-3,
                "a corner at {corner:?} is past the far face at x = {far}"
            );
        }
        let arm = sim.player().position
            + Quat::from_rotation_y(sim.player().yaw)
                * volume_of_slice(sim.player_hit_volumes(), BodyPart::RightArm).offset;
        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: Vec3::new(far - 1.0, arm.y, arm.z),
                direction: Vec3::X,
                range: 5.0,
                ignore: None,
            },
        )
        .expect("the shot meets the wall or the arm");
        assert_eq!(strike.tag, SurfaceTag::World, "a shot from behind the wall");
    }

    #[test]
    fn a_thin_wall_on_the_right_does_not_shorten_a_lean_to_the_left() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);

        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!((amount + 1.0).abs() < 1e-3, "{amount}");
    }

    #[test]
    fn a_thin_parapet_below_the_torso_does_not_shorten_the_lean() {
        let near = THIN_FACE;
        let parapet = (
            Vec3::new(-near - THIN_WALL, 0.0, -5.0),
            Vec3::new(-near, 0.7, 5.0),
        );
        // A fully right-leaned arm's lowest outer corner is 0.78 m up, so this clears it.
        let mut sim = sim_with_wall(parapet, 0.0);

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!((amount - 1.0).abs() < 1e-3, "{amount}");
    }

    #[test]
    fn switching_the_lean_from_the_open_side_to_a_thin_wall_stops_short_of_the_wall() {
        let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount() + 1.0).abs() < 1e-3,
            "the lean away from the wall never settled"
        );

        hold(&mut sim, &leaning(Some(LeanSide::Right)), 2 * SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!(amount > 0.1 && amount < 1.0, "{amount}");
        for corner in leaned_corners(&sim) {
            assert!(
                -corner.x <= THIN_FACE + 1e-3,
                "a corner at {corner:?} is past the near face {THIN_FACE} m out"
            );
        }
    }

    #[test]
    fn walking_while_leaning_covers_less_ground_than_walking_upright() {
        let travelled = |side: Option<LeanSide>| {
            let mut sim = open_sim();
            hold(&mut sim, &walking(side), 60);
            sim.player().position.z
        };

        let upright = travelled(None);
        let leaning = travelled(Some(LeanSide::Left));

        assert!(upright > 1.0, "upright barely moved: {upright}");
        assert!(leaning > 0.5, "a lean should slow, not stop: {leaning}");
        assert!(
            leaning < upright * 0.75,
            "leaning {leaning} m vs upright {upright} m"
        );
    }

    /// A dummy on a 0.3 m plinth 8 m ahead whose torso, 0.4 m wide, spans both the upright
    /// eye's line (x = 0) and the line of an eye leaned fully right (x = -0.35) at eye
    /// height; with `corner`, a wall across the upright line that leaves the right-leaned
    /// line open.
    fn corner_sim(corner: bool) -> SearchlightSim {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
        let wall = (Vec3::new(-0.2, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
        let boxes: Vec<_> = [Some(floor), Some(plinth), corner.then_some(wall)]
            .into_iter()
            .flatten()
            .collect();
        SearchlightSim::new(
            world_with(&boxes),
            Vec3::ZERO,
            &[Vec3::new(-0.175, 0.3, 8.0)],
            test_config(rifle_with(5), vec![]),
        )
    }

    /// Fires while holding `side` and ticks until the round has landed or ended; returns the
    /// feedback of the shot.
    fn fire_while(sim: &mut SearchlightSim, side: Option<LeanSide>) -> Vec<Feedback> {
        hold(sim, &leaning(side), SETTLE_TICKS);
        let shot = SearchlightCommand {
            fire: true,
            lean: side,
            ..SearchlightCommand::default()
        };
        run_until_settled(sim, &shot)
    }

    #[test]
    fn without_the_corner_the_same_upright_shot_hits_the_dummy() {
        let mut upright = corner_sim(false);

        let feedback = fire_while(&mut upright, None);

        assert!(hit(&feedback), "the dummy should stand in the open line");
        assert!(upright.dummy_body(0).expect("a dummy").health() < 100);
    }

    #[test]
    fn a_leaned_shot_hits_a_dummy_visible_only_past_the_corner() {
        let mut upright = corner_sim(true);
        let mut leaned = corner_sim(true);

        let upright_feedback = fire_while(&mut upright, None);
        let leaned_feedback = fire_while(&mut leaned, Some(LeanSide::Right));

        assert!(
            !hit(&upright_feedback),
            "the corner should cover the upright eye"
        );
        assert_eq!(upright.dummy_body(0).expect("a dummy").health(), 100);
        assert!(hit(&leaned_feedback), "the leaned eye sees past the corner");
        assert!(leaned.dummy_body(0).expect("a dummy").health() < 100);
    }

    #[test]
    fn restart_stands_the_player_upright() {
        let mut sim = open_sim();
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!(
            sim.player_lean().amount() < -0.99,
            "the lean never settled before the restart"
        );
        sim.kill_player();

        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );

        assert_eq!(sim.player_lean().amount(), 0.0);
        assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
    }

    #[test]
    fn sidestepping_into_a_wall_while_leaned_pulls_the_lean_in() {
        const FACE: f32 = -1.5;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        let wall = (Vec3::new(FACE - 1.0, 0.0, -5.0), Vec3::new(FACE, 4.0, 5.0));
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
        let sidestep = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };

        for tick in 0..400 {
            sim.tick(&sidestep, DT);

            let gap = sim.player_eye().x - FACE;
            assert!(
                gap >= 0.15 - 1e-3,
                "tick {tick}: the eye is {gap} m from the wall"
            );
        }

        assert!(
            sim.player().position.x < -0.8,
            "the player never reached the wall: {:?}",
            sim.player().position
        );
        assert!(
            sim.player_lean().amount() < 1.0,
            "still a full lean against the wall"
        );
    }

    /// How far the eye may sit from a stated height and still be there, in metres.
    const EYE_TOLERANCE: f32 = 0.01;

    /// The player's eye above the point the engine calls its feet, in metres.
    fn eye_above_feet(sim: &SearchlightSim) -> f32 {
        let player = sim.player();
        sim.player_eye().y - (player.position.y - sim.body.centre_above_feet(player.stance))
    }

    #[test]
    fn crouching_lowers_the_eye_every_tick_then_rests_at_crouched_height() {
        let mut sim = settled_on(flat_floor());
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert!(
            (eyes[0] - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye starts at standing height, got {}",
            eyes[0]
        );
        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] < pair[0] - 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
        assert!(
            (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height as the leg ends, got {}",
            eyes[CROUCH_TICKS]
        );
        assert!(
            (eye_above_feet(&sim) - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye rests at crouched height, got {}",
            eye_above_feet(&sim)
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }

    #[test]
    fn a_second_crouch_press_stands_the_player_up() {
        let mut sim = crouched_on(flat_floor());
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }

        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] > pair[0] + 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
        assert!(
            (eyes[CROUCH_TICKS] - STANDING_EYE).abs() < EYE_TOLERANCE,
            "after the crouch time the eye is at standing height, got {}",
            eyes[CROUCH_TICKS]
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    }

    #[test]
    fn pressing_crouch_mid_leg_turns_the_eye_back_toward_standing() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), 8);
        let lowest = eye_above_feet(&sim);
        let mut eyes = Vec::new();

        sim.tick(&crouch_press(), DT);
        eyes.push(eye_above_feet(&sim));
        for _ in 1..CROUCH_TICKS {
            sim.tick(&idle(), DT);
            eyes.push(eye_above_feet(&sim));
        }

        assert!(
            lowest < STANDING_EYE - 0.1 && lowest > CROUCHED_EYE + 0.1,
            "the first leg is part-way down, got {lowest}"
        );
        assert!(
            eyes[0] > lowest,
            "the eye rises on the tick of the second press: {lowest} then {}",
            eyes[0]
        );
        assert!(
            eyes.windows(2).all(|pair| pair[1] >= pair[0]),
            "the eye never dips again: {eyes:?}"
        );
        assert!(
            (eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the player is standing again, got {}",
            eye_above_feet(&sim)
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
    }

    #[test]
    fn walking_crouched_covers_less_ground_than_walking_standing() {
        let mut standing = settled_on(long_floor());
        let mut crouched = crouched_on(long_floor());

        let upright = covered(&mut standing, &walking(None), 60);
        let low = covered(&mut crouched, &walking(None), 60);

        assert!(upright > 3.0, "the standing player barely moved: {upright}");
        assert!(
            low > upright * 0.45 && low < upright * 0.55,
            "crouched {low} m vs standing {upright} m: half the pace"
        );
    }

    #[test]
    fn a_crouched_player_has_a_stance_scale_of_half_on_movement_speed() {
        let mut crouched = crouched_on(flat_floor());
        let mut standing = settled_on(flat_floor());
        crouched.tick(&walking(None), DT);
        standing.tick(&walking(None), DT);

        assert_eq!(
            movement_speed(&crouched, SourceLabel::Stance),
            [Verb::Scale(0.5)]
        );
        assert_eq!(movement_speed(&standing, SourceLabel::Stance), []);
        assert!((crouched.stat(Stat::MovementSpeed) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_crouched_leaning_player_moves_at_both_scales_multiplied() {
        let mut sim = crouched_on(flat_floor());

        sim.tick(&walking(Some(LeanSide::Left)), DT);

        assert!((sim.stat(Stat::MovementSpeed) - 0.25).abs() < 1e-5);
    }

    /// A floor and a slab 1.2 m above it, over the ground from 2 to 5 m ahead of the spawn.
    fn overhang_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(-3.0, 1.2, 2.0), Vec3::new(3.0, 2.5, 5.0)),
        ])
    }

    /// Walks `sim`'s player forward until it stands at least as far as `z` along the floor.
    fn walk_to(sim: &mut SearchlightSim, z: f32) {
        for _ in 0..600 {
            if sim.player().position.z >= z {
                return;
            }
            sim.tick(&walking(None), DT);
        }
        panic!(
            "the player never reached z = {z}, it is at {:?}",
            sim.player().position
        );
    }

    #[test]
    fn a_crouched_player_walks_under_a_1_2_m_overhang() {
        let mut standing = settled_on(overhang_world());
        let mut crouched = crouched_on(overhang_world());

        hold(&mut standing, &walking(None), 120);
        walk_to(&mut crouched, 5.6);

        assert!(
            standing.player().position.z < 2.0,
            "a standing player walked into the overhang, it is at {:?}",
            standing.player().position
        );
        assert_eq!(crouched.player().stance, moho_physics::Stance::Crouch);
    }

    /// A crouched player under the middle of the overhang, who has pressed crouch there and been
    /// refused.
    fn refused_under_the_overhang() -> SearchlightSim {
        const UNDERSIDE: f32 = 1.2;
        let mut sim = crouched_on(overhang_world());
        walk_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        let mut highest = sim.player_eye().y;
        for _ in 0..(CROUCH_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "the player stood up into the overhang"
        );
        assert!(
            highest < UNDERSIDE,
            "the eye rose to {highest} m, into the 1.2 m overhang"
        );
        sim
    }

    #[test]
    fn standing_under_an_overhang_is_refused_and_not_retried() {
        let mut sim = refused_under_the_overhang();

        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "once clear of the ceiling the player stood up by itself"
        );
        assert!(
            (sim.player_eye().y - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height, got {}",
            sim.player_eye().y
        );
    }

    #[test]
    fn player_stance_follows_the_body_once_a_rise_is_refused() {
        let under_overhang = refused_under_the_overhang();
        let under_gap_after_crouch = refused_under_the_gap(&crouch_press());
        let under_gap_after_prone = refused_under_the_gap(&prone_press());

        assert_eq!(under_overhang.player_stance(), Posture::Crouched);
        assert_eq!(under_gap_after_crouch.player_stance(), Posture::Prone);
        assert_eq!(under_gap_after_prone.player_stance(), Posture::Prone);
    }

    #[test]
    fn crouch_and_prone_pressed_together_want_prone_on_that_tick() {
        let mut sim = settled_for_prone_on(flat_floor());
        let both = SearchlightCommand {
            crouch: true,
            prone: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&both, DT);

        assert_eq!(sim.player_stance(), Posture::Prone);
    }

    #[test]
    fn crouching_again_once_clear_of_the_overhang_stands_up() {
        let mut sim = refused_under_the_overhang();
        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS);

        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
        assert!(
            (sim.player_eye().y - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height, got {}",
            sim.player_eye().y
        );
    }

    #[test]
    fn jump_while_crouched_stands_up_without_leaving_the_ground() {
        let mut sim = crouched_on(flat_floor());
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut states = Vec::new();

        for _ in 0..3 {
            sim.tick(&jump, DT);
            states.push(sim.player());
        }
        for _ in 3..(CROUCH_TICKS + 12) {
            sim.tick(&idle(), DT);
            states.push(sim.player());
        }

        for (tick, state) in states.iter().enumerate() {
            assert!(
                state.grounded && state.velocity.y.abs() < 0.5,
                "tick {}: the player left the ground, {state:?}",
                tick + 1
            );
        }
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
        assert!(
            (eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE,
            "after the crouch time the eye is at standing height, got {}",
            eye_above_feet(&sim)
        );
    }

    #[test]
    fn sprint_while_crouched_stands_up_then_sprints() {
        let mut sim = crouched_on(long_floor());
        hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
        let crouch_walk = ground_speed(&sim);
        let sprint = moving(1.0, 0.0, None, true);
        let mut rising = Vec::new();
        let mut unsettled_at_tick_1 = false;

        for tick in 1..CROUCH_TICKS {
            sim.tick(&sprint, DT);
            rising.push(ground_speed(&sim));
            if tick == 1 {
                unsettled_at_tick_1 = sim.player().from != moho_physics::Stance::Stand;
            }
        }
        let stamina_while_rising = sim.stamina();
        sim.tick(&sprint, DT);
        let after_leg = sim.player();
        let eye_after_leg = sim.player_eye().y;
        hold(&mut sim, &sprint, 30);

        assert!(
            (crouch_walk - 2.0).abs() < 0.1,
            "a crouched walk is half the 4 m/s walk, got {crouch_walk}"
        );
        assert!(
            rising.iter().all(|&speed| speed < 4.1),
            "the player sprinted while still rising: {rising:?}"
        );
        assert_eq!(
            stamina_while_rising, 5.0,
            "the rise drained stamina as if sprinting"
        );
        assert!(
            unsettled_at_tick_1,
            "the rise had not begun on the first sprint tick"
        );
        assert_eq!(after_leg.stance, moho_physics::Stance::Stand);
        assert_eq!(
            after_leg.from,
            moho_physics::Stance::Stand,
            "the leg is not settled on the 18th tick"
        );
        assert!(
            (eye_after_leg - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height on the 18th tick, got {eye_after_leg}"
        );
        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "once standing the player sprints at 7 m/s, got {}",
            ground_speed(&sim)
        );
    }

    const PRONE_EYE: f32 = 0.35;

    /// The lowest height a box of `half` extents rotated by `rotation` and centred `centre`
    /// high reaches.
    fn box_bottom(centre: f32, rotation: Quat, half: Vec3) -> f32 {
        let reach = |axis: Vec3, half: f32| (rotation * axis).y.abs() * half;
        centre - reach(Vec3::X, half.x) - reach(Vec3::Y, half.y) - reach(Vec3::Z, half.z)
    }

    #[test]
    fn a_crouched_and_a_prone_players_posed_volumes_stand_on_the_feet_point() {
        let cases = [
            ("crouched", crouched_on(flat_floor()), Posture::Crouched),
            ("prone", prone_on(flat_floor()), Posture::Prone),
        ];

        for (name, sim, posture) in cases {
            let player = sim.player();
            let feet = player.position.y - sim.body.centre_above_feet(player.stance);
            let posed = sim
                .posed_volumes()
                .iter()
                .map(|v| box_bottom(player.position.y + v.offset.y, v.rotation, v.half_extents))
                .fold(f32::MAX, f32::min);
            let authored = searchlight_rules::pose(posture)
                .iter()
                .map(|p| box_bottom(p.offset.y, p.rotation, p.half_extents))
                .fold(f32::MAX, f32::min);

            assert!(
                (posed - (feet + authored)).abs() < 5e-4,
                "{name}: the volumes reach {posed}; the feet are at {feet} and the authored \
                 pose reaches {authored} above them"
            );
        }
    }

    #[test]
    fn a_crouch_started_in_the_air_and_landed_has_its_posed_volumes_stand_on_the_floor() {
        let mut sim = settled_on(flat_floor());
        sim.tick(&jump_held(), DT);
        hold(&mut sim, &idle(), 5);
        assert!(!sim.player().grounded, "the player never left the ground");
        sim.tick(&crouch_press(), DT);

        hold(&mut sim, &idle(), 120);

        let player = sim.player();
        assert!(player.grounded, "the player never landed");
        assert_eq!(
            player.stance,
            moho_physics::Stance::Crouch,
            "the player is not crouched"
        );
        let feet = player.position.y - sim.body.centre_above_feet(player.stance);
        let authored = searchlight_rules::pose(Posture::Crouched)
            .iter()
            .map(|p| box_bottom(p.offset.y, p.rotation, p.half_extents))
            .fold(f32::MAX, f32::min);
        let posed = sim
            .posed_volumes()
            .iter()
            .map(|v| box_bottom(player.position.y + v.offset.y, v.rotation, v.half_extents))
            .fold(f32::MAX, f32::min);
        assert!(
            (posed - (feet + authored)).abs() < 5e-4,
            "the volumes reach {posed}; the feet are at {feet} and the authored pose reaches \
             {authored} above them"
        );
    }

    #[test]
    fn prone_from_standing_crouches_first_then_lies_down() {
        let mut sim = settled_for_prone_on(flat_floor());
        let mut states = Vec::new();
        let mut eyes = vec![eye_above_feet(&sim)];

        sim.tick(&prone_press(), DT);
        states.push(sim.player());
        eyes.push(eye_above_feet(&sim));
        for _ in 1..(CROUCH_TICKS + PRONE_TICKS) {
            sim.tick(&idle(), DT);
            states.push(sim.player());
            eyes.push(eye_above_feet(&sim));
        }

        for (tick, state) in states[..CROUCH_TICKS].iter().enumerate() {
            assert_eq!(
                state.stance,
                moho_physics::Stance::Crouch,
                "tick {}: the player went toward prone, not crouch",
                tick + 1
            );
        }
        assert_eq!(
            states[CROUCH_TICKS - 1].from,
            moho_physics::Stance::Crouch,
            "the crouch is not settled after the crouch time"
        );
        assert!(
            (eyes[CROUCH_TICKS] - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height after the crouch time, got {}",
            eyes[CROUCH_TICKS]
        );
        assert_eq!(
            states[CROUCH_TICKS].stance,
            moho_physics::Stance::Prone,
            "the prone leg starts on the tick after the crouch settles"
        );
        assert_ne!(
            states[CROUCH_TICKS + PRONE_TICKS - 2].from,
            moho_physics::Stance::Prone,
            "the player was prone a tick before the prone time had passed"
        );
        let lying = &states[CROUCH_TICKS + PRONE_TICKS - 1];
        assert_eq!(lying.stance, moho_physics::Stance::Prone);
        assert_eq!(
            lying.from,
            moho_physics::Stance::Prone,
            "the prone leg is not settled after the prone time more"
        );
        assert!(
            (eyes[CROUCH_TICKS + PRONE_TICKS] - PRONE_EYE).abs() < EYE_TOLERANCE,
            "the eye is at prone height after both times, got {}",
            eyes[CROUCH_TICKS + PRONE_TICKS]
        );
        for (tick, pair) in eyes.windows(2).enumerate() {
            assert!(
                pair[1] < pair[0] - 1e-4,
                "tick {}: the eye went from {} to {}",
                tick + 1,
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn player_stance_is_the_target_on_the_tick_of_the_press() {
        let mut sim = settled_for_prone_on(flat_floor());
        let standing = sim.player_stance();

        sim.tick(&prone_press(), DT);

        let after_prone_press = sim.player_stance();
        let body = sim.player().stance;
        assert_eq!(standing, Posture::Standing, "a settled player stands");
        assert_eq!(
            after_prone_press,
            Posture::Prone,
            "the stance shows the target on the tick of the press"
        );
        assert_ne!(
            body,
            moho_physics::Stance::Prone,
            "the body is still on its way down, so the stance is not read off the body"
        );

        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

        assert_eq!(
            sim.player_stance(),
            Posture::Prone,
            "it stays prone once down"
        );
    }

    #[test]
    fn each_key_from_prone_ends_in_its_stance() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        // (the key, what the first ticks hold, how many ticks until the body is settled, the
        // stance it ends in)
        let rows = [
            (
                "crouch",
                crouch_press(),
                PRONE_TICKS,
                moho_physics::Stance::Crouch,
            ),
            (
                "prone",
                prone_press(),
                CROUCH_TICKS + PRONE_TICKS,
                moho_physics::Stance::Stand,
            ),
            (
                "jump",
                jump,
                CROUCH_TICKS + PRONE_TICKS,
                moho_physics::Stance::Stand,
            ),
        ];

        for (key, press, ticks, expected) in rows {
            let mut sim = prone_on(flat_floor());
            let mut grounded = Vec::new();
            let mut states = Vec::new();
            let rest = idle();

            for tick in 0..ticks {
                let held = if tick == 0 || (key == "jump" && tick < 3) {
                    &press
                } else {
                    &rest
                };
                sim.tick(held, DT);
                let state = sim.player();
                grounded.push(state.grounded && state.velocity.y.abs() < 0.5);
                states.push(state);
            }

            if expected == moho_physics::Stance::Stand {
                assert_eq!(
                    states[0].stance,
                    moho_physics::Stance::Crouch,
                    "{key} from prone goes up through crouch"
                );
                assert_ne!(
                    states[ticks - 2].from,
                    moho_physics::Stance::Stand,
                    "{key} from prone: the body stood a tick before the crouch and prone times"
                );
            }
            let state = sim.player();
            assert_eq!(state.stance, expected, "{key} from prone");
            assert_eq!(
                state.from, expected,
                "{key} from prone: the body is not settled after {ticks} ticks"
            );
            assert!(
                grounded.iter().all(|&on_the_ground| on_the_ground),
                "{key} from prone: the player left the ground, {grounded:?}"
            );
        }
    }

    #[test]
    fn sprint_from_prone_stands_through_crouch_then_sprints() {
        let mut sim = prone_on(long_floor());
        hold(&mut sim, &moving(1.0, 0.0, None, false), 30);
        let crawl = ground_speed(&sim);
        let sprint = moving(1.0, 0.0, None, true);
        let mut rising = Vec::new();
        let mut stance_at_tick_1 = moho_physics::Stance::Prone;

        for tick in 1..(CROUCH_TICKS + PRONE_TICKS) {
            sim.tick(&sprint, DT);
            rising.push(ground_speed(&sim));
            if tick == 1 {
                stance_at_tick_1 = sim.player().stance;
            }
        }
        let stamina_while_rising = sim.stamina();
        sim.tick(&sprint, DT);
        let after_both_legs = sim.player();
        let eye_after_both_legs = sim.player_eye().y;
        hold(&mut sim, &sprint, 30);

        assert!(
            (crawl - 0.8).abs() < 0.1,
            "a crawl is a fifth of the 4 m/s walk, got {crawl}"
        );
        assert!(
            rising.iter().all(|&speed| speed < 4.1),
            "the player sprinted while still rising: {rising:?}"
        );
        assert_eq!(
            stamina_while_rising, 5.0,
            "the rise drained stamina as if sprinting"
        );
        assert_eq!(
            stance_at_tick_1,
            moho_physics::Stance::Crouch,
            "sprint from prone did not start up through crouch"
        );
        assert_eq!(after_both_legs.stance, moho_physics::Stance::Stand);
        assert_eq!(
            after_both_legs.from,
            moho_physics::Stance::Stand,
            "the legs are not settled after the crouch and prone times together"
        );
        assert!(
            (eye_after_both_legs - STANDING_EYE).abs() < EYE_TOLERANCE,
            "the eye is at standing height after both times, got {eye_after_both_legs}"
        );
        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "once standing the player sprints at 7 m/s, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn crawling_covers_less_ground_than_crouch_walking() {
        let mut crouched = crouched_on(long_floor());
        let mut lying = prone_on(long_floor());

        let crouch_walked = covered(&mut crouched, &walking(None), 60);
        let crawled = covered(&mut lying, &walking(None), 60);

        assert!(crawled > 0.3, "the prone player barely moved: {crawled}");
        assert!(
            crawled > crouch_walked * 0.3 && crawled < crouch_walked * 0.5,
            "crawled {crawled} m vs crouch-walked {crouch_walked} m: 0.2 against 0.5 of a walk"
        );
    }

    #[test]
    fn a_prone_player_has_a_stance_scale_of_a_fifth_on_movement_speed() {
        let mut lying = prone_on(flat_floor());
        lying.tick(&walking(None), DT);

        assert_eq!(
            movement_speed(&lying, SourceLabel::Stance),
            [Verb::Scale(0.2)]
        );
        assert!((lying.stat(Stat::MovementSpeed) - 0.2).abs() < 1e-5);
    }

    /// A floor and a slab 0.6 m above it, over the ground from 2 to 5 m ahead of the spawn.
    fn gap_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(-3.0, 0.6, 2.0), Vec3::new(3.0, 2.5, 5.0)),
        ])
    }

    /// Walks `sim`'s player forward until it is at least as far as `z` along the floor, at
    /// whatever pace its stance gives.
    fn crawl_to(sim: &mut SearchlightSim, z: f32) {
        for _ in 0..1500 {
            if sim.player().position.z >= z {
                return;
            }
            sim.tick(&walking(None), DT);
        }
        panic!(
            "the player never reached z = {z}, it is at {:?}",
            sim.player().position
        );
    }

    #[test]
    fn a_prone_player_crawls_under_a_0_6_m_gap() {
        let mut crouched = crouched_on(gap_world());
        let mut lying = prone_on(gap_world());

        hold(&mut crouched, &walking(None), 600);
        crawl_to(&mut lying, 5.6);

        assert!(
            crouched.player().position.z < 2.0,
            "a crouched player walked into the gap, it is at {:?}",
            crouched.player().position
        );
        assert_eq!(lying.player().stance, moho_physics::Stance::Prone);
    }

    /// A prone player under the middle of the gap, who has pressed `press` there and been
    /// refused.
    fn refused_under_the_gap(press: &SearchlightCommand) -> SearchlightSim {
        const UNDERSIDE: f32 = 0.6;
        let mut sim = prone_on(gap_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        sim.tick(press, DT);
        let mut highest = sim.player_eye().y;
        for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the player rose into the gap"
        );
        assert!(
            highest < UNDERSIDE,
            "the eye rose to {highest} m, into the 0.6 m gap"
        );
        sim
    }

    #[test]
    fn rising_under_a_low_gap_is_refused() {
        for (key, press) in [("crouch", crouch_press()), ("prone", prone_press())] {
            let mut sim = refused_under_the_gap(&press);

            crawl_to(&mut sim, 6.2);
            hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

            let state = sim.player();
            assert_eq!(
                (state.stance, state.from),
                (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
                "{key}: once clear of the gap the player rose by itself"
            );
        }
    }

    #[test]
    fn crouching_again_once_clear_of_the_gap_rises_to_crouch() {
        let mut sim = refused_under_the_gap(&crouch_press());
        crawl_to(&mut sim, 6.2);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);

        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), PRONE_TICKS);

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
        // Measured from the body's own feet (the hull centre less its height), since a long crawl
        // leaves the hull resting a skin above the floor.
        let feet = state.position.y - sim.body.centre_above_feet(state.stance);
        let eye_over_the_feet = sim.player_eye().y - feet;
        assert!(
            (eye_over_the_feet - CROUCHED_EYE).abs() < EYE_TOLERANCE,
            "the eye is at crouched height over the feet, got {eye_over_the_feet}"
        );
    }

    #[test]
    fn the_prone_key_from_prone_under_a_1_2_m_overhang_rises_to_crouch_and_stays() {
        let mut sim = prone_on(overhang_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let mut highest = sim.player_eye().y;

        sim.tick(&prone_press(), DT);
        for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
            sim.tick(&idle(), DT);
            highest = highest.max(sim.player_eye().y);
        }

        let under = sim.player();
        assert_eq!(
            (under.stance, under.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "the prone key under the overhang should rise to crouch and no further"
        );
        assert!(
            highest < 1.2,
            "the eye rose to {highest} m, into the overhang"
        );
        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS + CROUCH_TICKS);
        let clear = sim.player();
        assert_eq!(
            (clear.stance, clear.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "once clear of the overhang the player stood up by itself"
        );
    }

    #[test]
    fn a_second_prone_press_during_the_crouch_half_ends_standing_never_prone() {
        let mut sim = settled_for_prone_on(flat_floor());
        let mut stances = Vec::new();

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = if tick == 1 || tick == 5 {
                prone_press()
            } else {
                idle()
            };
            sim.tick(&command, DT);
            stances.push(sim.player().stance);
        }

        assert!(
            !stances.contains(&moho_physics::Stance::Prone),
            "the player reached prone: {stances:?}"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
        );
    }

    #[test]
    fn a_crouch_press_during_the_prone_leg_ends_settled_crouched() {
        let mut sim = settled_for_prone_on(flat_floor());

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = match tick {
                1 => prone_press(),
                25 => crouch_press(),
                _ => idle(),
            };
            sim.tick(&command, DT);
            if tick == 24 {
                assert_eq!(
                    sim.player().stance,
                    moho_physics::Stance::Prone,
                    "the prone leg was not running at tick 24"
                );
            }
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
    }

    #[test]
    fn a_jump_while_going_prone_never_leaves_the_ground_and_ends_standing() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut sim = settled_for_prone_on(flat_floor());
        let mut airborne = Vec::new();

        for tick in 1..=(CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS) {
            let command = match tick {
                1 => prone_press(),
                10..=12 => jump,
                _ => idle(),
            };
            sim.tick(&command, DT);
            let state = sim.player();
            if !state.grounded || state.velocity.y.abs() > 0.5 {
                airborne.push(tick);
            }
        }

        assert!(airborne.is_empty(), "left the ground on ticks {airborne:?}");
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Stand, moho_physics::Stance::Stand)
        );
    }

    #[test]
    fn sprint_held_while_prone_under_the_gap_stays_prone_at_crawl_pace_and_keeps_stamina() {
        let mut sim = prone_on(gap_world());
        crawl_to(&mut sim, 3.5);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let stamina = sim.stamina();
        let sprint = moving(1.0, 0.0, None, true);
        let mut fastest = 0.0_f32;

        for _ in 0..120 {
            sim.tick(&sprint, DT);
            fastest = fastest.max(ground_speed(&sim));
        }

        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone)
        );
        assert!(
            fastest <= 0.8 + 0.05,
            "the player moved at {fastest} m/s, over the 0.8 m/s crawl"
        );
        assert_eq!(sim.stamina(), stamina, "the refused sprint drained stamina");
    }

    #[test]
    fn a_ray_at_each_lying_part_hits_it_at_a_yaw_that_is_no_right_angle() {
        let lying = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let sim = turned(prone_on(flat_floor()), 1.0);

        for part in [
            BodyPart::Head,
            BodyPart::Torso,
            BodyPart::LeftLeg,
            BodyPart::RightLeg,
        ] {
            let slot = BodyPart::ALL
                .iter()
                .position(|&p| p == part)
                .expect("BodyPart::ALL lists every part");

            let struck = struck_from_above(&sim, lying[slot].offset);

            assert_eq!(struck, Some(SurfaceTag::Player(part)), "yaw 1.0: {part:?}");
        }
    }

    #[test]
    fn a_standing_player_goes_prone_in_front_of_the_gap_and_crawls_under() {
        let mut sim = settled_for_prone_on(gap_world());

        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS);
        let lying = sim.player();
        crawl_to(&mut sim, 5.6);

        assert_eq!(
            (lying.stance, lying.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the legs were not done in front of the gap"
        );
        assert!(lying.position.z < 1.0, "the player was already at the gap");
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }

    #[test]
    fn targets_never_get_a_prone_stature_though_the_player_has_one() {
        let config = prone_config();

        let target = standing_or_crouching_only(config.character_body);

        assert!(
            config.character_body.prone.is_some(),
            "the player lies down"
        );
        assert_eq!(target.prone, None);
        assert_eq!(target.standing, config.character_body.standing);
        assert_eq!(target.crouched, config.character_body.crouched);
    }

    #[test]
    fn a_prone_press_just_after_take_off_still_ends_prone_after_landing() {
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut sim = settled_for_prone_on(flat_floor());
        let mut airborne_when_the_crouch_settled = false;

        sim.tick(&jump, DT);
        for tick in 2..=200 {
            let command = if tick == 4 { prone_press() } else { idle() };
            sim.tick(&command, DT);
            if tick == 4 + CROUCH_TICKS {
                airborne_when_the_crouch_settled = !sim.player().grounded;
            }
        }

        assert!(
            airborne_when_the_crouch_settled,
            "the crouch half settled on the ground, so this proves nothing"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the prone press was lost while the player was in the air"
        );
    }

    #[test]
    fn walking_off_a_ledge_during_the_crouch_half_still_ends_prone_after_landing() {
        // The floor ends at z = 0.5 and drops 3 m.
        let world = world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
            (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
        ]);
        let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        for _ in 0..300 {
            if sim.player().position.z >= 0.7 {
                break;
            }
            sim.tick(&walking(None), DT);
        }
        assert!(
            sim.player().grounded,
            "the player was off the ledge already"
        );
        let press = SearchlightCommand {
            prone: true,
            ..walking(None)
        };
        let mut airborne_when_the_crouch_settled = false;

        sim.tick(&press, DT);
        for tick in 2..=300 {
            sim.tick(&walking(None), DT);
            if tick == CROUCH_TICKS {
                airborne_when_the_crouch_settled = !sim.player().grounded;
            }
        }
        hold(&mut sim, &idle(), 200);

        assert!(
            airborne_when_the_crouch_settled,
            "the player was on the ground when the crouch half settled"
        );
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
            "the prone press was lost while the player was in the air"
        );
    }

    /// A floor and a wall 0.6 m to the player's left (+X) at the spawn, running 3 m either way.
    fn wall_beside_world() -> PhysicsWorld {
        world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
            (Vec3::new(0.6, 0.0, -3.0), Vec3::new(1.0, 2.0, 3.0)),
        ])
    }

    #[test]
    fn a_wall_beside_a_prone_player_stops_the_turn() {
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: 0.02,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let mut lying = prone_on(wall_beside_world());
        let mut standing = settled_for_prone_on(wall_beside_world());
        let mut in_the_open = prone_on(flat_floor());
        let mut furthest = f32::MIN;

        for _ in 0..120 {
            lying.tick(&turn, DT);
            furthest = furthest.max(lying.player().yaw);
        }
        hold(&mut standing, &turn, 120);
        hold(&mut in_the_open, &turn, 120);

        assert!(
            furthest > 0.5 && furthest < 0.6,
            "the lying player's view turned to {furthest} rad: a 1.8 m body 0.35 m from the wall \
             clears it only up to about 0.57 rad"
        );
        assert!(
            (standing.player().yaw - 2.4).abs() < 1e-3,
            "a standing player turns freely, got {}",
            standing.player().yaw
        );
        assert!(
            (in_the_open.player().yaw - 2.4).abs() < 1e-3,
            "a lying player in the open turns freely, got {}",
            in_the_open.player().yaw
        );
    }

    fn swing(yaw_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        }
    }

    /// The signed turn from yaw `before` to yaw `after`, in `(-PI, PI]`.
    fn turned_by(before: f32, after: f32) -> f32 {
        let wrapped = (after - before + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
        wrapped - std::f32::consts::PI
    }

    #[test]
    fn a_fast_swing_prone_turns_at_most_the_prone_rate() {
        let cap = prone_turn_per_tick();
        // (the swing asked, the turn taken); 3.0 rad stays clear of the wrap at PI.
        let rows = [(1.5, cap), (-3.0, -cap), (cap / 2.0, cap / 2.0)];

        for (asked, expected) in rows {
            let mut lying = prone_on(flat_floor());
            let before = lying.player().yaw;

            lying.tick(&swing(asked), DT);

            let turn = turned_by(before, lying.player().yaw);
            assert!(
                (turn - expected).abs() < 1e-4,
                "a swing of {asked} rad turned the lying view {turn}, expected {expected}"
            );
        }
        let mut standing = settled_for_prone_on(flat_floor());
        let before = standing.player().yaw;
        standing.tick(&swing(1.5), DT);
        let standing_turn = turned_by(before, standing.player().yaw);
        assert!(
            (standing_turn - 1.5).abs() < 1e-3,
            "a standing view turns freely, got {standing_turn}"
        );
    }

    #[test]
    fn the_excess_of_a_prone_swing_is_dropped_not_carried() {
        let mut lying = prone_on(flat_floor());
        lying.tick(&swing(1.5), DT);
        let after_swing = lying.player().yaw;

        hold(&mut lying, &idle(), 30);

        assert_eq!(lying.player().yaw, after_swing);
    }

    #[test]
    fn a_fast_swing_during_the_prone_leg_turns_at_most_the_prone_rate() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&prone_press(), DT);
        let cap = prone_turn_per_tick();

        for _ in 0..10 {
            let state = sim.player();
            assert_ne!(state.from, state.stance, "the prone leg is not running");
            let before = state.yaw;

            sim.tick(&swing(1.5), DT);

            let turn = turned_by(before, sim.player().yaw);
            assert!(
                (turn - cap).abs() < 1e-4,
                "turned {turn} in the prone leg, the cap is {cap}"
            );
        }
    }

    /// A prone player on the prone tuning who has just pressed crouch, so the prone leg runs
    /// up toward crouched.
    fn rising_from_prone() -> SearchlightSim {
        let mut sim = prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        sim.drain_feedback();
        let state = sim.player();
        assert_ne!(state.from, state.stance, "the rising leg is not running");
        sim
    }

    #[test]
    fn a_fast_swing_rising_from_prone_turns_at_most_the_prone_rate() {
        let mut sim = rising_from_prone();
        let cap = prone_turn_per_tick();

        for _ in 0..10 {
            let before = sim.player().yaw;

            sim.tick(&swing(1.5), DT);

            let turn = turned_by(before, sim.player().yaw);
            assert!(
                (turn - cap).abs() < 1e-4,
                "turned {turn} rising from prone, the cap is {cap}"
            );
        }
    }

    #[test]
    fn firing_rising_from_prone_spends_no_round() {
        let mut sim = rising_from_prone();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let mut feedback = Vec::new();

        for _ in 0..30 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the rising leg had ended");
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn pressing_prone_crouched_while_swinging_turns_at_most_the_prone_rate() {
        let mut sim = crouched_for_prone_with_a_rifle();
        let before = sim.player().yaw;
        let press_and_swing = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };

        sim.tick(&press_and_swing, DT);

        let turn = turned_by(before, sim.player().yaw);
        let cap = prone_turn_per_tick();
        assert!(
            (turn - cap).abs() < 1e-4,
            "the tick that starts the prone leg turned {turn}, the cap is {cap}"
        );
    }

    #[test]
    fn pressing_prone_standing_while_swinging_turns_freely_as_only_a_crouch_leg_starts() {
        let mut sim = settled_for_prone_on(flat_floor());
        let before = sim.player().yaw;
        let press_and_swing = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };

        sim.tick(&press_and_swing, DT);

        let turn = turned_by(before, sim.player().yaw);
        assert!(
            (turn - 1.5).abs() < 1e-3,
            "a standing player starting the crouch leg turns freely, turned {turn}"
        );
    }

    #[test]
    fn firing_held_through_a_whole_stance_change_fires_only_once_settled_at_the_target() {
        // (what, the body at the start, the key that changes it, the stance it ends in)
        let cases = [
            (
                "down to prone",
                settled_for_prone_on(flat_floor()),
                prone_press(),
                moho_physics::Stance::Prone,
            ),
            (
                "up from prone",
                prone_on(flat_floor()),
                prone_press(),
                moho_physics::Stance::Stand,
            ),
        ];

        for (what, mut sim, press, target) in cases {
            sim.drain_feedback();
            let mut settled_at = None;
            let mut first_shot = None;

            for tick in 0..150 {
                let command = SearchlightCommand {
                    fire: true,
                    ..if tick == 0 { press } else { idle() }
                };
                let rounds = sim.rifle().magazine().unwrap().rounds();

                sim.tick(&command, DT);

                let state = sim.player();
                if settled_at.is_none() && (state.from, state.stance) == (target, target) {
                    settled_at = Some(tick);
                }
                if first_shot.is_none() && sim.rifle().magazine().unwrap().rounds() < rounds {
                    first_shot = Some(tick);
                }
                sim.drain_feedback();
            }

            assert!(settled_at.is_some(), "{what}: the body never settled");
            assert_eq!(
                first_shot, settled_at,
                "{what}: the first shot is on the tick the body settles"
            );
        }
    }

    #[test]
    fn a_crouched_player_in_the_air_wanting_prone_turns_freely_until_the_prone_leg_can_start() {
        // The floor ends at z = 0.5 and drops 3 m.
        let world = world_with(&[
            (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 0.5)),
            (Vec3::new(-30.0, -4.0, 0.5), Vec3::new(30.0, -3.0, 60.0)),
        ]);
        let mut sim = SearchlightSim::new(world, Vec3::new(0.0, 0.0, -3.0), &[], prone_config());
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        for _ in 0..300 {
            if !sim.player().grounded {
                break;
            }
            sim.tick(&walking(None), DT);
        }
        let state = sim.player();
        assert!(!state.grounded, "the player never left the ledge");
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch)
        );
        let cap = prone_turn_per_tick();
        let mut press = SearchlightCommand {
            prone: true,
            ..swing(1.5)
        };
        let mut airborne_ticks = 0;
        let mut capped_on_the_ground = false;

        for _ in 0..200 {
            let before = sim.player();
            let settled_crouch =
                before.from == before.stance && before.stance == moho_physics::Stance::Crouch;
            if !settled_crouch {
                break;
            }

            sim.tick(&press, DT);
            press.prone = false;

            let turn = turned_by(before.yaw, sim.player().yaw);
            if before.grounded {
                assert!(
                    (turn - cap).abs() < 1e-4,
                    "the tick the prone leg can start turned {turn}, the cap is {cap}"
                );
                capped_on_the_ground = true;
            } else {
                airborne_ticks += 1;
                assert!(
                    (turn - 1.5).abs() < 1e-3,
                    "airborne tick {airborne_ticks} turned {turn}: the body is not prone"
                );
            }
        }

        assert!(airborne_ticks > 5, "the fall was too short to pin anything");
        assert!(
            capped_on_the_ground,
            "the player never landed to start the leg"
        );
    }

    /// What one tick of a swing-and-fire did to a body, with the leg as the tick found it and
    /// left it.
    #[derive(Debug)]
    struct LegTick {
        settled_before: bool,
        settled_after: bool,
        turn: f32,
        fired: bool,
    }

    /// Ticks `sim` `count` times, `first` on the first and a plain swing-and-fire after, and
    /// records each.
    fn swing_and_fire(
        sim: &mut SearchlightSim,
        first: SearchlightCommand,
        count: usize,
    ) -> Vec<LegTick> {
        let held = SearchlightCommand {
            fire: true,
            ..swing(1.5)
        };
        (0..count)
            .map(|tick| {
                let command = if tick == 0 {
                    SearchlightCommand {
                        fire: true,
                        movement: CharacterCommand {
                            yaw_delta: 1.5,
                            ..first.movement
                        },
                        ..first
                    }
                } else {
                    held
                };
                let before = sim.player();
                let rounds = sim.rifle().magazine().unwrap().rounds();

                sim.tick(&command, DT);

                let after = sim.player();
                sim.drain_feedback();
                LegTick {
                    settled_before: before.from == before.stance,
                    settled_after: after.from == after.stance,
                    turn: turned_by(before.yaw, after.yaw),
                    fired: sim.rifle().magazine().unwrap().rounds() < rounds,
                }
            })
            .collect()
    }

    #[test]
    fn the_tick_a_prone_leg_ends_turns_capped_and_fires_only_once_settled() {
        let cap = prone_turn_per_tick();
        let cases = [
            ("rising from prone", crouch_press(), true),
            ("lying down from crouched", prone_press(), false),
        ];

        for (what, press, rising) in cases {
            let mut sim = if rising {
                prone_on(flat_floor())
            } else {
                crouched_for_prone_with_a_rifle()
            };
            sim.drain_feedback();

            let ticks = swing_and_fire(&mut sim, press, 90);

            let first_settled = ticks
                .iter()
                .position(|tick| tick.settled_after)
                .expect("the leg ends");
            let first_fired = ticks.iter().position(|tick| tick.fired);
            assert_eq!(
                first_fired,
                Some(first_settled),
                "{what}: the first shot is on the tick the leg ends: {ticks:?}"
            );
            for (i, tick) in ticks.iter().enumerate() {
                assert!(
                    !tick.fired || tick.settled_after,
                    "{what}: tick {i} fired mid-leg: {tick:?}"
                );
                let capped = !rising || !tick.settled_before || i == 0;
                let expected = if capped { cap } else { 1.5 };
                assert!(
                    (tick.turn - expected).abs() < 1e-3,
                    "{what}: tick {i} turned {} not {expected}: {tick:?}",
                    tick.turn
                );
            }
        }
    }

    #[test]
    fn reversing_a_prone_leg_mid_way_keeps_the_turn_capped_and_the_hands_busy() {
        let cap = prone_turn_per_tick();
        let mut sim = rising_from_prone();
        let mut ticks = swing_and_fire(&mut sim, SearchlightCommand::default(), 10);

        ticks.extend(swing_and_fire(&mut sim, prone_press(), 90));

        let first_settled = ticks
            .iter()
            .skip(10)
            .position(|tick| tick.settled_after)
            .map(|i| i + 10)
            .expect("the reversed leg ends");
        for (i, tick) in ticks.iter().enumerate() {
            assert!(
                (tick.turn - cap).abs() < 1e-3,
                "tick {i} turned {} not the cap {cap}: {tick:?}",
                tick.turn
            );
            assert!(
                !tick.fired || i >= first_settled,
                "tick {i} fired before the reversed leg ended at {first_settled}: {tick:?}"
            );
        }
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }

    #[test]
    fn a_fast_swing_prone_does_not_cap_the_pitch() {
        let mut lying = prone_on(flat_floor());
        let before = lying.player().pitch;
        let command = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta: 0.3,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        lying.tick(&command, DT);

        let looked = (lying.player().pitch - before).abs();
        assert!(
            (looked - 0.3).abs() < 1e-4,
            "the pitch moved {looked} of the 0.3 asked"
        );
    }

    /// A crouched player on the prone tuning with a loaded rifle, at rest.
    fn crouched_for_prone_with_a_rifle() -> SearchlightSim {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "pressing crouch never crouched the player"
        );
        sim.drain_feedback();
        sim
    }

    fn fire_command() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn firing_during_the_prone_leg_spends_no_round() {
        let mut sim = crouched_for_prone_with_a_rifle();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let press_and_fire = SearchlightCommand {
            prone: true,
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut feedback = Vec::new();

        sim.tick(&press_and_fire, DT);
        feedback.extend(sim.drain_feedback());
        for _ in 0..30 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the prone leg had ended");
        assert_eq!(state.stance, moho_physics::Stance::Prone);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn firing_during_the_crouch_leg_spends_no_round() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.drain_feedback();
        let rounds = sim.rifle().magazine().unwrap().rounds();
        let crouch_and_fire = SearchlightCommand {
            crouch: true,
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut feedback = Vec::new();

        sim.tick(&crouch_and_fire, DT);
        feedback.extend(sim.drain_feedback());
        for _ in 0..5 {
            sim.tick(&fire_command(), DT);
            feedback.extend(sim.drain_feedback());
        }

        let state = sim.player();
        assert_ne!(state.from, state.stance, "the crouch leg had ended");
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
        assert!(
            feedback.is_empty(),
            "a refused pull gives no feedback: {feedback:?}"
        );
    }

    #[test]
    fn firing_once_prone_fires() {
        let mut sim = crouched_for_prone_with_a_rifle();
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), PRONE_TICKS + SETTLE_TICKS);
        sim.drain_feedback();
        let rounds = sim.rifle().magazine().unwrap().rounds();

        sim.tick(&fire_command(), DT);

        assert_eq!(sim.drain_feedback(), [Feedback::Fired]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds - 1);
    }

    #[test]
    fn crouching_while_holding_sprint_stays_crouched_until_sprint_is_pressed_again() {
        let mut sim = settled_on(long_floor());
        hold(&mut sim, &sprinting(false), 20);
        let sprint_speed = ground_speed(&sim);

        sim.tick(&sprinting(true), DT);
        hold(&mut sim, &sprinting(false), 60);
        let held_stance = sim.player().stance;
        let held_speed = ground_speed(&sim);
        hold(&mut sim, &moving(1.0, 0.0, None, false), 2);
        hold(&mut sim, &sprinting(false), 60);

        assert!(
            (sprint_speed - 7.0).abs() < 0.5,
            "the player was sprinting before crouching, got {sprint_speed}"
        );
        assert_eq!(
            held_stance,
            moho_physics::Stance::Crouch,
            "a sprint key held through the crouch stood the player up"
        );
        assert!(
            (held_speed - 2.0).abs() < 0.1,
            "crouched with sprint held walks at half pace, got {held_speed}"
        );
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Stand,
            "pressing sprint again did not stand the player up"
        );
        assert!(
            (ground_speed(&sim) - 7.0).abs() < 0.1,
            "standing, the player sprints, got {}",
            ground_speed(&sim)
        );
    }

    #[test]
    fn a_jump_held_through_the_stand_up_does_not_jump_when_the_player_stands() {
        let mut sim = crouched_on(flat_floor());
        let mut airborne = Vec::new();

        for tick in 1..=40 {
            sim.tick(&jump_held(), DT);
            let state = sim.player();
            if !state.grounded || state.velocity.y.abs() > 0.5 {
                airborne.push((tick, state.velocity.y));
            }
        }
        let standing = sim.is_standing();
        hold(&mut sim, &idle(), 2);
        sim.tick(&jump_held(), DT);
        let rise = sim.player().velocity.y;

        assert!(
            airborne.is_empty(),
            "the player left the ground: {airborne:?}"
        );
        assert!(standing, "the player never stood");
        assert!(rise > 1.0, "a fresh jump press did not jump, got {rise}");
    }

    #[test]
    fn a_crouch_pressed_with_jump_still_held_after_standing_up_crouches() {
        let mut sim = crouched_on(flat_floor());
        hold(&mut sim, &jump_held(), 40);
        assert!(sim.is_standing(), "the held jump never stood the player up");

        sim.tick(
            &SearchlightCommand {
                crouch: true,
                ..jump_held()
            },
            DT,
        );
        hold(&mut sim, &jump_held(), 40);

        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }

    #[test]
    fn a_crouch_pressed_while_holding_jump_on_flat_ground_crouches() {
        let mut sim = settled_on(flat_floor());
        hold(&mut sim, &jump_held(), 120);
        assert!(sim.player().grounded, "the player is still in the air");

        sim.tick(
            &SearchlightCommand {
                crouch: true,
                ..jump_held()
            },
            DT,
        );
        hold(&mut sim, &jump_held(), 40);

        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }

    #[test]
    fn a_jump_held_across_a_restart_does_not_stand_a_crouch_pressed_after_it() {
        let mut sim = crouched_on(flat_floor());
        sim.kill_player();
        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..jump_held()
            },
            DT,
        );
        hold(&mut sim, &jump_held(), 120);

        sim.tick(
            &SearchlightCommand {
                crouch: true,
                ..jump_held()
            },
            DT,
        );
        hold(&mut sim, &jump_held(), 40);

        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
    }
    #[test]
    fn restarting_while_crouched_stands_the_player_with_no_stale_sprint_press() {
        let mut sim = crouched_on(flat_floor());
        sim.kill_player();
        let restart_holding_shift = SearchlightCommand {
            restart: true,
            sprint: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&restart_holding_shift, DT);

        assert!(sim.is_standing(), "the restarted player is not standing");
        assert_eq!(
            struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the restarted player's head is not at standing height"
        );
        let crouch_holding_shift = SearchlightCommand {
            crouch: true,
            sprint: true,
            ..SearchlightCommand::default()
        };
        sim.tick(&crouch_holding_shift, DT);
        hold(
            &mut sim,
            &SearchlightCommand {
                sprint: true,
                ..SearchlightCommand::default()
            },
            40,
        );
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "a Shift held across the restart counted as a press"
        );
    }

    #[test]
    fn sprint_pressed_under_the_overhang_is_refused_and_not_retried() {
        let mut sim = refused_under_the_overhang();
        let mut speeds = Vec::new();

        for _ in 0..30 {
            sim.tick(&moving(1.0, 0.0, None, true), DT);
            speeds.push(ground_speed(&sim));
        }
        let stamina = sim.stamina();
        let stance = sim.player().stance;
        walk_to(&mut sim, 5.8);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert_eq!(stance, moho_physics::Stance::Crouch);
        assert!(
            speeds.last().is_some_and(|speed| (speed - 2.0).abs() < 0.1),
            "the player walks at crouch speed, got {speeds:?}"
        );
        assert!(
            speeds.iter().all(|&speed| speed < 2.1),
            "the player sped past crouch speed: {speeds:?}"
        );
        assert_eq!(stamina, 5.0, "the refused stand-up drained stamina");
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "once clear the player stood up by itself"
        );
    }

    #[test]
    fn sprint_pressed_mid_leg_turns_the_rise_back_and_sprints_only_once_standing() {
        let mut sim = settled_on(long_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), 8);
        let lowest = sim.player_eye().y;
        let sprint = moving(1.0, 0.0, None, true);
        let mut ticks = Vec::new();

        for _ in 0..40 {
            sim.tick(&sprint, DT);
            ticks.push((
                sim.is_standing(),
                ground_speed(&sim),
                sim.stamina(),
                sim.player_eye().y,
            ));
        }

        assert!(
            ticks[0].3 > lowest,
            "the eye did not turn back up: {lowest} then {}",
            ticks[0].3
        );
        assert!(
            // Strictly while the eye rises; once standing it rests, within the settle's noise.
            ticks.windows(2).all(|pair| {
                let slack = if pair[0].0 { 1e-4 } else { 0.0 };
                pair[1].3 >= pair[0].3 - slack
            }),
            "the eye dipped on the way up: {ticks:?}"
        );
        for (tick, (standing, speed, stamina, _)) in ticks.iter().enumerate() {
            if !standing {
                assert!(
                    *speed < 4.1 && *stamina == 5.0,
                    "tick {}: sprinting before standing, speed {speed}, stamina {stamina}",
                    tick + 1
                );
            }
        }
        assert!(ticks.iter().any(|t| !t.0), "the player was never rising");
        let last = ticks.last().expect("forty ticks");
        assert!(last.0, "the player never stood");
        assert!((last.1 - 7.0).abs() < 0.1, "sprint speed, got {}", last.1);
    }

    #[test]
    fn crouching_while_sprinting_ends_the_sprint_on_the_press_tick_and_stamina_recovers() {
        let mut sim = settled_on(long_floor());
        hold(&mut sim, &moving(1.0, 0.0, None, true), 30);
        let sprint_speed = ground_speed(&sim);
        let drained = sim.stamina();
        let mut speeds = Vec::new();

        sim.tick(&sprinting(true), DT);
        let after_press = sim.stamina();
        speeds.push(ground_speed(&sim));
        for _ in 0..90 {
            sim.tick(&sprinting(false), DT);
            speeds.push(ground_speed(&sim));
        }

        assert!(
            (sprint_speed - 7.0).abs() < 0.5,
            "sprinting, got {sprint_speed}"
        );
        assert!(
            after_press > drained,
            "the press tick still drained stamina: {drained} then {after_press}"
        );
        assert!(
            speeds.windows(2).all(|pair| pair[1] <= pair[0] + 1e-3),
            "the player sped up after crouching: {speeds:?}"
        );
        assert!(speeds[0] < sprint_speed, "no slowing on the press tick");
        assert!(
            (speeds[90] - 2.0).abs() < 0.1,
            "crouched with sprint held walks at half pace, got {}",
            speeds[90]
        );
        assert!(
            sim.stamina() > drained + 0.5,
            "stamina did not recover while crouched: {drained} then {}",
            sim.stamina()
        );
    }

    #[test]
    fn a_crouch_press_on_the_tick_the_lean_is_released_does_both() {
        let mut sim = settled_on(flat_floor());
        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
        assert!((sim.player_lean().amount() + 1.0).abs() < 1e-4);
        let both = SearchlightCommand {
            crouch: true,
            lean: None,
            ..SearchlightCommand::default()
        };

        sim.tick(&both, DT);
        let lean_after_one = sim.player_lean().amount().abs();
        let stance_after_one = sim.player().stance;
        let eye_after_one = eye_above_feet(&sim);
        hold(&mut sim, &idle(), SETTLE_TICKS);

        assert_eq!(
            stance_after_one,
            moho_physics::Stance::Crouch,
            "the crouch press was lost"
        );
        assert!(
            eye_after_one < STANDING_EYE - 1e-3,
            "the eye did not start down on the press tick, got {eye_after_one}"
        );
        assert!(
            lean_after_one < 1.0 - 1e-3,
            "the lean release was lost, still {lean_after_one}"
        );
        assert_eq!(sim.player_lean().amount(), 0.0, "the lean never came back");
        assert_eq!(sim.player().stance, moho_physics::Stance::Crouch);
        assert!((eye_above_feet(&sim) - CROUCHED_EYE).abs() < EYE_TOLERANCE);
        assert_eq!(
            struck_from_the_feet(&sim, Vec3::new(0.0, 1.025, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the head is not over the crouched body"
        );
    }

    #[test]
    fn crouch_presses_while_dead_are_ignored_and_the_restarted_player_stands() {
        let mut sim = settled_on(flat_floor());
        sim.kill_player();

        for _ in 0..3 {
            sim.tick(&crouch_press(), DT);
            sim.tick(&idle(), DT);
        }
        let dead_stance = sim.player().stance;
        sim.tick(
            &SearchlightCommand {
                restart: true,
                ..SearchlightCommand::default()
            },
            DT,
        );
        hold(&mut sim, &idle(), 40);

        assert_eq!(
            dead_stance,
            moho_physics::Stance::Stand,
            "a crouch press while dead changed the stance"
        );
        assert_eq!(sim.player().stance, moho_physics::Stance::Stand);
        assert!(sim.is_standing(), "the restarted player is not standing");
        assert!((eye_above_feet(&sim) - STANDING_EYE).abs() < EYE_TOLERANCE);
        assert_eq!(
            struck_from_the_feet(&sim, Vec3::new(0.0, 1.635, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the restarted player's head is not at standing height"
        );
    }

    /// How far the eye of `sim`'s resting player moves, in metres and the world frame, when the
    /// player holds a lean toward `side` until it settles (a full lean unless a wall stops it).
    fn eye_shift_of_a_full_lean(sim: &mut SearchlightSim, side: LeanSide) -> Vec3 {
        let at_rest = sim.player_eye();

        hold(sim, &leaning(Some(side)), SETTLE_TICKS);

        sim.player_eye() - at_rest
    }

    #[test]
    fn a_full_lean_shifts_the_eye_in_every_stance() {
        // At yaw 0 the player's right is -X. The shift is the stance's: 0.35 m crouched (the
        // standing reach) and 0.2 m prone.
        let rows = [
            ("crouched", crouched_on(flat_floor()), 0.35),
            ("prone", prone_on(flat_floor()), 0.2),
        ];

        for (stance, mut sim, expected) in rows {
            let moved = eye_shift_of_a_full_lean(&mut sim, LeanSide::Right);

            assert!(
                moved.x < -0.05,
                "{stance}: the eye did not move right: {moved:?}"
            );
            assert!(
                moved.distance(Vec3::new(-expected, 0.0, 0.0)) < 0.01,
                "{stance}: the eye moved {moved:?}, expected {expected} m to the right"
            );
        }
    }

    #[test]
    fn a_prone_lean_reaches_less_far_than_a_crouched_one() {
        let mut crouched = crouched_on(flat_floor());
        let mut prone = prone_on(flat_floor());

        let crouched_reach = eye_shift_of_a_full_lean(&mut crouched, LeanSide::Right).length();
        let prone_reach = eye_shift_of_a_full_lean(&mut prone, LeanSide::Right).length();

        assert!(
            prone_reach > 0.05,
            "the prone eye hardly moved: {prone_reach}"
        );
        assert!(
            prone_reach < crouched_reach - 0.05,
            "prone reached {prone_reach} m, crouched {crouched_reach} m"
        );
    }

    #[test]
    fn a_wall_stops_a_crouched_lean_short() {
        const FACE: f32 = 0.45;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // At yaw 0 the player's right is -X.
        let wall = (
            Vec3::new(-FACE - 1.0, 0.0, -5.0),
            Vec3::new(-FACE, 4.0, 5.0),
        );
        let mut sim = crouched_on(world_with(&[floor, wall]));

        let moved = eye_shift_of_a_full_lean(&mut sim, LeanSide::Right);

        assert!(
            sim.player_eye().x > -FACE,
            "the eye went through the wall at {}: {:?}",
            -FACE,
            sim.player_eye()
        );
        assert!(
            moved.length() <= FACE - 0.15 + 1e-3,
            "the eye is {} m out, within 0.15 m of the wall at {FACE}",
            moved.length()
        );
        assert!(
            (moved.length() - (FACE - 0.15)).abs() < 0.02,
            "the lean should use all the room, the eye moved {}",
            moved.length()
        );
    }

    /// The 1.4 m crate whose end is at x = -0.44 (it runs off toward +X) across z in [0.6, 0.9],
    /// the player at the origin facing +Z and an enemy 8 m ahead and 3 m to the right, aiming at
    /// `aim_at`; not yet spawned. Seen from the enemy, a point on the player's line of x -0.35 or
    /// further right clears the crate's end and one at x -0.12 or further left is behind it.
    fn crate_end_scene(aim_at: BodyPart) -> SearchlightSim {
        let crate_box = (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 1.4, 0.9));
        let enemy = Vec3::new(-3.0, 0.0, 8.0);
        let toward_player = enemy + Vec3::new(0.1, 0.0, -0.28);
        let arena = arena_with(&[crate_box], Vec3::ZERO, &[enemy], &[toward_player]);
        let mut config = crouching_config();
        config.enemy.patrol_speed = 0.0;
        config.enemy_aim_at = aim_at;
        SearchlightSim::with_start(arena, config, Start::Empty)
    }

    /// [`crate_end_scene`] with the player crouched and holding a settled lean toward `side`, and
    /// the enemy spawned.
    fn crouched_crate_end_duel(side: Option<LeanSide>, aim_at: BodyPart) -> SearchlightSim {
        let mut sim = crate_end_scene(aim_at);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        assert_eq!(
            sim.player().stance,
            moho_physics::Stance::Crouch,
            "pressing crouch never crouched the player"
        );
        hold(&mut sim, &leaning(side), SETTLE_TICKS);
        assert_eq!(
            sim.player_lean().side(),
            side,
            "the lean never settled: {:?}",
            sim.player_lean()
        );
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        sim
    }

    #[test]
    fn leaning_past_a_crate_end_crouched_is_seen() {
        let mut behind = crouched_crate_end_duel(None, BodyPart::LeftLeg);
        let mut leaning_out = crouched_crate_end_duel(Some(LeanSide::Right), BodyPart::LeftLeg);

        let hidden = run_leaning(&mut behind, None, 60);
        let seen = run_leaning(&mut leaning_out, Some(LeanSide::Right), 60);

        assert_eq!(
            enemy_fired_count(&hidden),
            0,
            "the crouched player was seen behind the crate: {hidden:?}"
        );
        assert!(
            enemy_fired_count(&seen) >= 1,
            "the enemy never saw the crouched player lean out: {seen:?}"
        );
    }

    #[test]
    fn shots_at_hidden_parts_of_a_crouched_lean_strike_the_crate() {
        // `None`: the shot is fired but strikes the crate, never the player.
        let cases = [
            (BodyPart::Head, Some(BodyPart::Head)),
            (BodyPart::RightArm, Some(BodyPart::RightArm)),
            (BodyPart::LeftLeg, None),
            (BodyPart::RightLeg, None),
            (BodyPart::LeftArm, None),
        ];
        for (aim_at, outcome) in cases {
            let mut sim = crouched_crate_end_duel(Some(LeanSide::Right), aim_at);

            let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 30);

            assert!(
                enemy_fired_count(&feedback) >= 1,
                "{aim_at:?}: the enemy never fired: {feedback:?}"
            );
            let hits = parts_hit(&feedback);
            match outcome {
                Some(part) => {
                    assert!(!hits.is_empty(), "{aim_at:?}: no shot landed: {feedback:?}");
                    assert!(
                        hits.iter().all(|&struck| struck == part),
                        "{aim_at:?}: struck {hits:?}, expected only {part:?}"
                    );
                }
                None => assert!(
                    hits.is_empty(),
                    "{aim_at:?}: a shot reached the player past the crate: {hits:?}"
                ),
            }
        }
    }

    /// What a ray along the body's width strikes first, cast at `above_feet` (in the facing frame
    /// of a player facing +Z at yaw 0, measured from the feet) from 3 m out on the `from_left`
    /// side, or on the right when not.
    fn struck_from_the_side(
        sim: &SearchlightSim,
        above_feet: Vec3,
        from_left: bool,
    ) -> Option<SurfaceTag> {
        let position = sim.player().position;
        let feet = Vec3::new(position.x, 0.0, position.z);
        let outward = if from_left { Vec3::X } else { Vec3::NEG_X };
        resolve_shot(
            &sim.world,
            ShotRay {
                origin: feet + above_feet + outward * 3.0,
                direction: -outward,
                range: 10.0,
                ignore: None,
            },
        )
        .map(|strike| strike.tag)
    }

    #[test]
    fn a_prone_lean_moves_the_head_0_2_m_right_and_leaves_the_legs() {
        let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let mut sim = prone_on(flat_floor());
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the lean never settled"
        );
        // At yaw 0 the player's right is -X.
        let leaned_head = prone[0].offset + Vec3::new(-0.2, 0.0, 0.0);

        let at_leaned_head = struck_from_the_feet(&sim, leaned_head);
        let at_rest_head = struck_from_the_feet(&sim, prone[0].offset);
        let at_left_leg = struck_from_the_side(&sim, prone[4].offset, true);
        let at_right_leg = struck_from_the_side(&sim, prone[5].offset, false);

        assert_eq!(
            at_leaned_head,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a ray at the head 0.2 m to the right"
        );
        assert_ne!(
            at_rest_head,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the head was still where the body is not leaned"
        );
        assert_eq!(
            at_left_leg,
            Some(SurfaceTag::Player(BodyPart::LeftLeg)),
            "a ray at the left leg's rest position"
        );
        assert_eq!(
            at_right_leg,
            Some(SurfaceTag::Player(BodyPart::RightLeg)),
            "a ray at the right leg's rest position"
        );
    }

    #[test]
    fn a_wall_beside_a_prone_player_stops_the_lean_at_the_room_in_prone_shifts() {
        const FACE: f32 = 0.5;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // At yaw 0 the player's right is -X. The standing body fits, so the wall is met by
        // crawling toward it.
        let wall = (
            Vec3::new(-FACE - 1.0, 0.0, -5.0),
            Vec3::new(-FACE, 4.0, 5.0),
        );
        let mut sim = prone_on(world_with(&[floor, wall]));
        let crawl = SearchlightCommand {
            movement: CharacterCommand {
                right: 1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &crawl, 16);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let gap = FACE + sim.player().position.x;
        assert!(
            (0.26..0.34).contains(&gap),
            "the lying player should rest 0.26 to 0.34 m from the wall, at {gap}"
        );
        let at_rest = sim.player_eye();

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let moved = (sim.player_eye() - at_rest).length();
        let room = (gap - 0.15) / 0.2;
        assert!(
            sim.player_eye().x > -FACE,
            "the eye went through the wall: {:?}",
            sim.player_eye()
        );
        assert!(
            (sim.player_lean().amount() - room).abs() < 0.03,
            "the lean should use the room {room} (0.15 m clear of the wall, in 0.2 m shifts), \
             got {}",
            sim.player_lean().amount()
        );
        assert!(
            (moved - (gap - 0.15)).abs() < 0.01,
            "the eye should end 0.15 m short of the wall, it moved {moved} of {gap}"
        );
    }

    #[test]
    fn the_lean_blends_between_crouched_and_prone_shifts_over_the_prone_leg() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        // Right is -X at yaw 0.
        let sideways = |sim: &SearchlightSim| sim.player().eye_position().x - sim.player_eye().x;
        assert!(
            (sideways(&sim) - 0.35).abs() < 1e-3,
            "the crouched lean should sit 0.35 m out, at {}",
            sideways(&sim)
        );
        let press = SearchlightCommand {
            prone: true,
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        let held = leaning(Some(LeanSide::Right));
        let mut offsets = vec![sideways(&sim)];
        let mut off_the_fraction = Vec::new();

        sim.tick(&press, DT);
        for tick in 0..(PRONE_TICKS + 5) {
            let fraction = sim.leg_fraction();
            let offset = sideways(&sim);
            if (offset - (0.35 - 0.15 * fraction)).abs() > 2e-3 {
                off_the_fraction.push((tick, fraction, offset));
            }
            offsets.push(offset);
            sim.tick(&held, DT);
        }

        let one_tick = 0.15 / PRONE_TICKS as f32;
        for (tick, pair) in offsets.windows(2).enumerate() {
            assert!(
                pair[1] <= pair[0] + 1e-4,
                "tick {tick}: the shift grew from {} to {}",
                pair[0],
                pair[1]
            );
            assert!(
                pair[0] - pair[1] <= one_tick + 5e-4,
                "tick {tick}: the shift jumped from {} to {}, more than one tick's {one_tick}",
                pair[0],
                pair[1]
            );
        }
        assert!(
            off_the_fraction.is_empty(),
            "the shift left the leg fraction on (tick, fraction, shift): {off_the_fraction:?}"
        );
        let last = offsets.last().copied().expect("ticks were recorded");
        assert!(
            (last - 0.2).abs() < 1e-3,
            "the lean should settle 0.2 m out, at {last}"
        );
    }

    /// How far the eye sits right of its unleaned place at yaw 0 (right is -X), in metres.
    fn eye_out_to_the_right(sim: &SearchlightSim) -> f32 {
        sim.player().eye_position().x - sim.player_eye().x
    }

    /// The roll of the view in radians, positive right.
    fn view_roll(sim: &SearchlightSim) -> f32 {
        sim.player_lean().roll(&sim.lean_view_tuning())
    }

    fn prone_command_leaning(side: Option<LeanSide>) -> SearchlightCommand {
        SearchlightCommand {
            prone: true,
            lean: side,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn standing_up_from_prone_with_a_held_lean_blends_shift_and_roll_up_without_a_jump() {
        let mut sim = prone_on(flat_floor());
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        let held = leaning(Some(LeanSide::Right));
        let mut shifts = vec![eye_out_to_the_right(&sim)];
        let mut rolls = vec![view_roll(&sim)];

        sim.tick(&prone_command_leaning(Some(LeanSide::Right)), DT);
        for _ in 0..(PRONE_TICKS + CROUCH_TICKS + 10) {
            shifts.push(eye_out_to_the_right(&sim));
            rolls.push(view_roll(&sim));
            sim.tick(&held, DT);
        }

        let shift_step = 0.15 / PRONE_TICKS as f32 + 5e-4;
        let roll_step = 6.0_f32.to_radians() / PRONE_TICKS as f32 + 5e-4;
        for (tick, pair) in shifts.windows(2).enumerate() {
            assert!(
                pair[1] >= pair[0] - 1e-4,
                "tick {tick}: shift fell {pair:?}"
            );
            assert!(
                pair[1] - pair[0] <= shift_step,
                "tick {tick}: shift jumped {pair:?}, more than {shift_step}"
            );
        }
        for (tick, pair) in rolls.windows(2).enumerate() {
            assert!(pair[1] >= pair[0] - 1e-4, "tick {tick}: roll fell {pair:?}");
            assert!(
                pair[1] - pair[0] <= roll_step,
                "tick {tick}: roll jumped {pair:?}, more than {roll_step}"
            );
        }
        assert!((shifts[0] - 0.2).abs() < 1e-3, "starts at {}", shifts[0]);
        assert!((rolls[0] - 6.0_f32.to_radians()).abs() < 1e-3);
        let (shift, roll) = (shifts[shifts.len() - 1], rolls[rolls.len() - 1]);
        assert!((shift - 0.35).abs() < 1e-3, "ends at {shift}");
        assert!(
            (roll - 12.0_f32.to_radians()).abs() < 1e-3,
            "ends at {roll}"
        );
    }

    #[test]
    fn a_prone_left_lean_mirrors_the_right() {
        let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let mut sim = prone_on(flat_floor());
        let at_rest = sim.player_eye();

        hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

        let moved = sim.player_eye() - at_rest;
        assert!(
            moved.distance(Vec3::new(0.2, 0.0, 0.0)) < 0.01,
            "left is +X at yaw 0: {moved:?}"
        );
        assert!(
            (view_roll(&sim) + 6.0_f32.to_radians()).abs() < 1e-4,
            "rolled toward the left: {}",
            view_roll(&sim)
        );
        assert_eq!(
            struck_from_the_feet(&sim, prone[0].offset + Vec3::new(0.2, 0.0, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a ray at the head 0.2 m to the left"
        );
        assert_ne!(
            struck_from_the_feet(&sim, prone[0].offset),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the head was still where the body is not leaned"
        );
    }

    #[test]
    fn a_prone_lean_follows_the_players_facing() {
        let prone = searchlight_rules::pose(searchlight_rules::Stance::Prone);
        let mut sim = turned(prone_on(flat_floor()), FRAC_PI_2);
        let at_rest = sim.player_eye();

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        // Facing +X, right is +Z.
        let moved = sim.player_eye() - at_rest;
        assert!(
            moved.distance(Vec3::new(0.0, 0.0, 0.2)) < 0.01,
            "the eye moved {moved:?}"
        );
        assert_eq!(
            struck_from_the_feet(&sim, prone[0].offset + Vec3::new(-0.2, 0.0, 0.0)),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "a ray at the head 0.2 m along the body's right"
        );
        assert_ne!(
            struck_from_the_feet(&sim, prone[0].offset),
            Some(SurfaceTag::Player(BodyPart::Head)),
            "the head was still where the body is not leaned"
        );
    }

    #[test]
    fn a_prone_player_behind_a_1_4_m_crate_stays_unseen_leaning_either_way() {
        let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
        let prone_leaning = |boxes: &[(Vec3, Vec3)], side: LeanSide| {
            let mut sim = prone_scene_aiming_at(boxes, BodyPart::Torso);
            hold(&mut sim, &idle(), SETTLE_TICKS);
            sim.tick(&prone_press(), DT);
            hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
            assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
            assert!((sim.player_lean().amount().abs() - 1.0).abs() < 1e-4);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");
            sim
        };
        for side in [LeanSide::Left, LeanSide::Right] {
            let mut behind = prone_leaning(&[crate_box], side);
            let mut in_the_open = prone_leaning(&[], side);

            let hidden = run_leaning(&mut behind, Some(side), 90);
            let exposed = run_leaning(&mut in_the_open, Some(side), 90);

            assert_eq!(enemy_fired_count(&hidden), 0, "{side:?}: {hidden:?}");
            assert!(parts_hit(&hidden).is_empty(), "{side:?}: {hidden:?}");
            assert!(
                enemy_fired_count(&exposed) >= 1,
                "{side:?}: with no crate the enemy never saw the prone player: {exposed:?}"
            );
        }
    }

    #[test]
    fn a_wall_on_the_left_does_not_shorten_a_prone_lean_to_the_right() {
        const FACE: f32 = 0.5;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // At yaw 0 the player's left is +X.
        let wall = (Vec3::new(FACE, 0.0, -5.0), Vec3::new(FACE + 1.0, 4.0, 5.0));
        let mut sim = prone_on(world_with(&[floor, wall]));
        let crawl_left = SearchlightCommand {
            movement: CharacterCommand {
                right: -1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        hold(&mut sim, &crawl_left, 16);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let gap = FACE - sim.player().position.x;
        assert!(
            (0.26..0.34).contains(&gap),
            "the lying player should rest 0.26 to 0.34 m from the wall, at {gap}"
        );

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the wall on the far side clamped the lean to {}",
            sim.player_lean().amount()
        );
        assert!(
            (eye_out_to_the_right(&sim) - 0.2).abs() < 1e-3,
            "the eye is {} m out",
            eye_out_to_the_right(&sim)
        );
    }

    #[test]
    fn a_thin_post_beside_the_prone_arm_holds_the_lean_short_of_it() {
        const FACE: f32 = 0.35;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // 5 cm thin, 0.25 m high, beside the lying arm's depth; right is -X at yaw 0. The eye is
        // 0.35 m up, over it, and a standing arm's samples are higher and nearer the hips.
        let post = (
            Vec3::new(-FACE - 0.05, 0.0, 0.3),
            Vec3::new(-FACE, 0.25, 0.5),
        );
        let mut sim = prone_on(world_with(&[floor, post]));

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!(
            amount > 0.1 && amount < 0.6,
            "the lean should stop where the arm reaches the post, at {amount}"
        );
        let state = sim.player();
        for volume in sim.player_hit_volumes() {
            let in_the_post = volume_corners(volume).into_iter().any(|corner| {
                let at = state.position + corner;
                // In the post or pushed through it below its top.
                at.x < -FACE + 1e-3 && (0.3..0.5).contains(&at.z) && at.y < 0.25
            });
            assert!(
                !in_the_post,
                "a corner of {:?} is in or through the post at a lean of {amount}",
                volume.tag
            );
        }
    }

    #[test]
    fn a_thin_plank_beside_a_prone_player_lets_the_lean_reach_its_full_shift() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // The lying arm leaned out reaches 0.45 m; a standing arm's would reach 0.6.
        let plank = (Vec3::new(-0.60, 0.0, -5.0), Vec3::new(-0.55, 4.0, 5.0));
        let mut sim = prone_on(world_with(&[floor, plank]));

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the plank clamped the lean to {}",
            sim.player_lean().amount()
        );
        assert!(
            (eye_out_to_the_right(&sim) - 0.2).abs() < 1e-3,
            "the eye is {} m out",
            eye_out_to_the_right(&sim)
        );
    }

    #[test]
    fn a_thin_partition_level_with_the_crouched_arm_holds_the_lean_short_of_it() {
        const FACE: f32 = 0.5;
        const TOP: f32 = 0.85;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // 5 cm thin and below the crouched eye (1.05 m), over the crouched torso and arm (0.4 to
        // 0.9 m); right is -X at yaw 0.
        let partition = (
            Vec3::new(-FACE - 0.05, 0.0, -5.0),
            Vec3::new(-FACE, TOP, 5.0),
        );
        let mut sim = crouched_on(world_with(&[floor, partition]));

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        assert!(
            amount > 0.1 && amount < 0.6,
            "the lean should stop where the arm reaches the partition, at {amount}"
        );
        let state = sim.player();
        for volume in sim.player_hit_volumes() {
            let in_the_partition = volume_corners(volume).into_iter().any(|corner| {
                let at = state.position + corner;
                // In the partition or pushed through it below its top.
                at.x < -FACE + 1e-3 && at.y < TOP
            });
            assert!(
                !in_the_partition,
                "a corner of {:?} is in or through the partition at a lean of {amount}",
                volume.tag
            );
        }
    }

    #[test]
    fn a_low_thin_partition_level_with_the_crouched_arm_holds_the_lean_short_of_it() {
        const FACE: f32 = 0.5;
        const TOP: f32 = 0.4;
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // 5 cm thin, level with the crouched arm's lower end and far below the eye, so only the
        // posed arm's room stops the lean; right is -X at yaw 0.
        let partition = (
            Vec3::new(-FACE - 0.05, 0.0, -5.0),
            Vec3::new(-FACE, TOP, 5.0),
        );
        let mut sim = crouched_on(world_with(&[floor, partition]));

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        let amount = sim.player_lean().amount();
        let state = sim.player();
        for volume in sim.player_hit_volumes() {
            let in_the_partition = volume_corners(volume).into_iter().any(|corner| {
                let at = state.position + corner;
                at.x < -FACE + 1e-3 && at.y < TOP
            });
            assert!(
                !in_the_partition,
                "a corner of {:?} is in or through the low partition at a lean of {amount}",
                volume.tag
            );
        }
    }

    #[test]
    fn a_thin_parapet_below_the_crouched_torso_lets_the_lean_reach_its_full_shift() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
        // 0.3 m high: under the leaned torso and arm, whose lowest corners stay above 0.36 m.
        let parapet = (Vec3::new(-0.55, 0.0, -5.0), Vec3::new(-0.5, 0.3, 5.0));
        let mut sim = crouched_on(world_with(&[floor, parapet]));

        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

        assert!(
            (sim.player_lean().amount() - 1.0).abs() < 1e-4,
            "the parapet clamped the lean to {}",
            sim.player_lean().amount()
        );
        assert!(
            (eye_out_to_the_right(&sim) - 0.35).abs() < 1e-3,
            "the eye is {} m out",
            eye_out_to_the_right(&sim)
        );
    }

    #[test]
    fn a_lean_begun_part_way_through_the_prone_leg_never_passes_the_crouched_shift() {
        let mut sim = settled_for_prone_on(flat_floor());
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        let held = leaning(Some(LeanSide::Right));
        let mut samples = Vec::new();

        sim.tick(&prone_press(), DT);
        for tick in 1..(PRONE_TICKS + SETTLE_TICKS) {
            let command = if tick < 20 { idle() } else { held };
            sim.tick(&command, DT);
            samples.push((tick, sim.player_lean().amount(), eye_out_to_the_right(&sim)));
        }

        for &(tick, amount, out) in &samples {
            assert!(
                out <= amount * 0.35 + 1e-3,
                "tick {tick}: the eye is {out} m out at a lean of {amount}, past the crouched \
                 shift"
            );
            assert!(out >= -1e-3, "tick {tick}: the eye went left: {out}");
        }
        let &(_, amount, out) = samples.last().expect("ticks were sampled");
        assert!((amount - 1.0).abs() < 1e-4, "the lean ended at {amount}");
        assert!((out - 0.2).abs() < 1e-3, "the lean settled {out} m out");
        assert_eq!(sim.player().stance, moho_physics::Stance::Prone);
    }

    #[test]
    fn the_muzzle_rolls_with_the_lean_of_the_stance() {
        // (the stance's sim, the roll of a full lean expected in degrees)
        let rows = [
            ("crouched", crouched_on(flat_floor()), 12.0_f32),
            ("prone", prone_on(flat_floor()), 6.0_f32),
        ];

        for (stance, mut sim, degrees) in rows {
            let angle = |sim: &SearchlightSim| {
                let offset = sim.muzzle_position(Vec3::ZERO, Vec3::Z);
                offset.y.atan2(offset.x)
            };
            let upright = angle(&sim);

            hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

            let rolled = (angle(&sim) - upright).abs().to_degrees();
            assert!(
                (rolled - degrees).abs() < 0.1,
                "{stance}: the muzzle rolled {rolled} degrees, expected {degrees}"
            );
        }
    }

    #[test]
    fn the_rifles_lift_grows_toward_prones_through_the_leg_from_crouched() {
        let mut sim = settled_for_prone_on(flat_floor());
        let prone_lift = sim.held_body_tuning().prone_lift;
        let mut on_the_leg = 0;

        for tick in 0..90 {
            let press = if tick == 0 { prone_press() } else { idle() };
            sim.tick(&press, DT);
            let (from, to, fraction) = sim.stance_leg();
            if (from, to) == (Posture::Crouched, Posture::Prone) {
                on_the_leg += 1;
                let VerticalHold::Eye { lift } = sim.vertical_hold() else {
                    panic!("tick {tick}: pinned to the floor");
                };
                assert!(
                    (lift - prone_lift * fraction).abs() < 1e-6,
                    "tick {tick}: the lift is {lift} at {fraction} of the way down"
                );
            }
        }

        assert!(on_the_leg > 1, "the leg takes more than a tick");
    }

    /// How low a stance is: 2 standing, 1 crouched, 0 prone.
    fn height_of(stance: Posture) -> u8 {
        match stance {
            Posture::Standing => 2,
            Posture::Crouched => 1,
            Posture::Prone => 0,
        }
    }

    #[test]
    fn the_drawn_posture_is_the_lower_stance_of_a_change_from_its_first_tick_to_its_last() {
        let mut sim = settled_for_prone_on(flat_floor());
        assert_eq!(sim.drawn_posture(), Posture::Standing, "a settled player");
        // The press that starts each run of ticks: a crouch, a rise, a lie down, a rise.
        let script = [
            (crouch_press(), 30),
            (crouch_press(), 30),
            (prone_press(), 70),
            (prone_press(), 90),
        ];
        let mut legs = std::collections::BTreeSet::new();

        for (press, ticks) in script {
            for tick in 0..ticks {
                let command = if tick == 0 { press } else { idle() };
                sim.tick(&command, DT);

                let (from, to, _) = sim.stance_leg();
                let lower = if height_of(from) <= height_of(to) {
                    from
                } else {
                    to
                };
                assert_eq!(
                    sim.drawn_posture(),
                    lower,
                    "tick {tick} of the run: the leg runs from {from:?} to {to:?}"
                );
                legs.insert(format!("{from:?} to {to:?}"));
            }
        }

        for leg in [
            "Standing to Crouched",
            "Crouched to Standing",
            "Crouched to Prone",
        ] {
            assert!(
                legs.contains(leg),
                "the run never made the leg {leg}: {legs:?}"
            );
        }
        assert_eq!(
            sim.drawn_posture(),
            Posture::Standing,
            "the run ends standing"
        );
    }

    fn carry_request(request: CarryRequest) -> SearchlightCommand {
        SearchlightCommand {
            low_ready: Some(request),
            ..idle()
        }
    }

    #[test]
    fn a_raise_that_crosses_a_stance_change_ends_on_the_tick_fire_is_allowed() {
        const RAISE_TICKS: u32 = 3;
        let mut config = prone_config();
        config.rifle_carry = CarryTuning {
            lower_ticks: 2,
            raise_ticks: RAISE_TICKS,
        };
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        sim.tick(&carry_request(CarryRequest::Lower), DT);
        hold(&mut sim, &idle(), 60);
        assert_eq!(sim.carry_pose(), CarryPose::LowReady);
        let prone_low_ready = sim.held_pose();
        assert_ne!(
            prone_low_ready,
            crate::tuning::SHIPPED_LOW_READY,
            "lying down, the rifle rests at prone's own low-ready"
        );
        sim.tick(&crouch_press(), DT);
        while sim.drawn_posture() == Posture::Prone {
            sim.tick(&idle(), DT);
        }
        sim.tick(&idle(), DT);
        let on_the_way = sim.held_pose();
        assert!(
            on_the_way != prone_low_ready && on_the_way != crate::tuning::SHIPPED_LOW_READY,
            "the drawn posture changed the low-ready goal and the rifle is on its way, at \
             {on_the_way:?}"
        );

        let mut script = vec![carry_request(CarryRequest::Raise)];
        script.extend([idle(); 6]);
        let ticks: Vec<(CarryPose, HeldPose)> = script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                (sim.carry_pose(), sim.held_pose())
            })
            .collect();

        let up = ticks
            .iter()
            .position(|(carry, _)| *carry == CarryPose::Shouldered)
            .expect("the carry comes up");
        assert_eq!(
            up, RAISE_TICKS as usize,
            "the raise takes its ticks, whatever the stance change under it"
        );
        for (index, (_, pose)) in ticks.iter().enumerate() {
            assert_eq!(
                *pose == HeldPose::SHOULDERED,
                index >= up,
                "tick {index}: the rifle is at {pose:?}, the carry comes up on tick {up}"
            );
        }
    }

    const LOWER: u32 = 5;
    const RAISE: u32 = 3;

    fn carrying_config(spares: Vec<Magazine>) -> SimConfig {
        let mut config = test_config(
            crate::test_support::rifle_from(crate::test_support::mag(30, 5)),
            spares,
        );
        config.move_settings.crouch_ticks = u16::try_from(CROUCH_TICKS).expect("a short leg");
        config.move_settings.prone_ticks = u16::try_from(PRONE_TICKS).expect("a short leg");
        config.rifle_carry = CarryTuning {
            lower_ticks: LOWER,
            raise_ticks: RAISE,
        };
        config
    }

    /// A settled player whose carry lowers in `LOWER` ticks and raises in `RAISE`, which are not
    /// the prone leg's ticks; lying down first when `prone`.
    fn carrying_sim(prone: bool, spares: Vec<Magazine>) -> SearchlightSim {
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], carrying_config(spares));
        hold(&mut sim, &idle(), SETTLE_TICKS);
        if prone {
            sim.tick(&prone_press(), DT);
            hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        }
        sim
    }

    fn lowered(mut sim: SearchlightSim) -> SearchlightSim {
        sim.tick(&carry_request(CarryRequest::Lower), DT);
        hold(&mut sim, &idle(), 2 * PRONE_TICKS);
        assert_eq!(sim.carry_pose(), CarryPose::LowReady);
        sim
    }

    /// Ticks idle until the drawn posture is `posture`, returning the sim on that tick.
    fn until_drawn(sim: &mut SearchlightSim, posture: Posture) {
        for _ in 0..4 * PRONE_TICKS {
            if sim.drawn_posture() == posture {
                return;
            }
            sim.tick(&idle(), DT);
        }
        panic!("the drawn posture never became {posture:?}");
    }

    /// The ticks, counted from the one just run as 0, the rifle takes to reach `goal`.
    fn ticks_to_reach(sim: &mut SearchlightSim, goal: HeldPose) -> usize {
        for ticks in 1..=4 * PRONE_TICKS {
            sim.tick(&idle(), DT);
            if sim.held_pose() == goal {
                return ticks;
            }
        }
        panic!("the rifle never reached {goal:?}");
    }

    fn within(pose: &HeldPose, a: &HeldPose, b: &HeldPose) -> bool {
        let fields = |p: &HeldPose| [p.down, p.back, p.side, p.pitch, p.yaw, p.roll];
        fields(pose)
            .iter()
            .zip(fields(a).iter().zip(fields(b)))
            .all(|(value, (a, b))| (a.min(b) - 1e-6..=a.max(b) + 1e-6).contains(value))
    }

    #[test]
    fn going_prone_with_the_rifle_lowered_eases_to_proness_low_ready_over_the_prone_ticks() {
        let mut sim = lowered(carrying_sim(false, vec![]));
        assert_eq!(sim.held_pose(), crate::tuning::SHIPPED_LOW_READY);
        sim.tick(&prone_press(), DT);
        until_drawn(&mut sim, Posture::Prone);
        let prone_ready = crate::tuning::low_ready_for(Posture::Prone);

        assert_eq!(sim.held_ease.goal(), prone_ready);
        assert_ne!(sim.held_pose(), prone_ready);
        let took = ticks_to_reach(&mut sim, prone_ready);
        assert_eq!(took, PRONE_TICKS, "the ease takes the prone leg's ticks");
    }

    #[test]
    fn rising_from_prone_with_the_rifle_lowered_eases_back_over_the_prone_ticks_within_both_poses()
    {
        let mut sim = lowered(carrying_sim(true, vec![]));
        let prone_ready = crate::tuning::low_ready_for(Posture::Prone);
        let standing_ready = crate::tuning::SHIPPED_LOW_READY;
        assert_eq!(sim.held_pose(), prone_ready);
        sim.tick(&crouch_press(), DT);
        while sim.drawn_posture() == Posture::Prone {
            assert_eq!(
                sim.held_pose(),
                prone_ready,
                "the pose holds through the leg"
            );
            sim.tick(&idle(), DT);
        }

        assert_eq!(sim.held_ease.goal(), standing_ready);
        let mut took = None;
        for ticks in 1..=2 * PRONE_TICKS {
            sim.tick(&idle(), DT);
            let pose = sim.held_pose();
            assert!(
                within(&pose, &prone_ready, &standing_ready),
                "tick {ticks}: the rifle overshoots to {pose:?}"
            );
            if pose == standing_ready && took.is_none() {
                took = Some(ticks);
            }
        }
        assert_eq!(
            took,
            Some(PRONE_TICKS),
            "the ease takes the prone leg's ticks"
        );
    }

    #[test]
    fn lowering_from_shouldered_while_prone_takes_the_lower_ticks() {
        let mut sim = carrying_sim(true, vec![]);
        let prone_ready = crate::tuning::low_ready_for(Posture::Prone);
        assert_eq!(sim.held_pose(), HeldPose::SHOULDERED);

        sim.tick(&carry_request(CarryRequest::Lower), DT);

        let mut took = 0;
        while sim.held_pose() != prone_ready {
            sim.tick(&idle(), DT);
            took += 1;
            assert!(took <= 4 * LOWER, "the rifle never reached low-ready");
        }
        assert_eq!(took, LOWER);
    }

    #[test]
    fn crouched_low_ready_is_the_standing_one_and_the_stances_say_how_they_differ() {
        use crate::tuning::{low_ready_for, low_stance_for};

        assert_eq!(
            low_ready_for(Posture::Crouched),
            low_ready_for(Posture::Standing)
        );
        assert_ne!(
            low_ready_for(Posture::Prone),
            low_ready_for(Posture::Standing)
        );
        let crouch = low_stance_for(Posture::Crouched).expect("a crouched body is drawn low");
        let prone = low_stance_for(Posture::Prone).expect("a prone body is drawn low");
        assert!(crouch.on_sole);
        assert_eq!(crouch.hand_floor, None);
        assert!(!prone.on_sole);
        assert_eq!(prone.hand_floor, Some(0.05));
    }

    #[test]
    fn a_raise_at_prone_low_ready_allows_fire_on_the_tick_it_does_standing() {
        let up_after = |prone: bool| {
            let mut sim = lowered(carrying_sim(prone, vec![]));
            let mut script = vec![carry_request(CarryRequest::Raise)];
            script.extend([idle(); 6]);
            script
                .iter()
                .position(|command| {
                    sim.tick(command, DT);
                    sim.carry_pose() == CarryPose::Shouldered
                })
                .expect("the carry comes up")
        };

        assert_eq!(up_after(true), up_after(false));
        assert_eq!(up_after(true), RAISE as usize);
    }

    #[test]
    fn a_reload_while_lowered_prone_keeps_the_rifle_on_the_work_pose_until_it_ends() {
        let mut sim = lowered(carrying_sim(true, vec![crate::test_support::mag(30, 30)]));
        let prone_ready = crate::tuning::low_ready_for(Posture::Prone);
        let reload = SearchlightCommand {
            reload: true,
            ..idle()
        };
        sim.tick(&reload, DT);
        let mut reloading_ticks = 0;

        while sim.is_reloading() {
            sim.tick(&idle(), DT);
            reloading_ticks += 1;
            assert!(reloading_ticks < 1000, "the reload never ends");
            if sim.is_reloading() && reloading_ticks >= RAISE as usize {
                assert_eq!(
                    sim.held_pose(),
                    crate::tuning::SHIPPED_WORK_POSE,
                    "tick {reloading_ticks}"
                );
                assert_eq!(sim.held_ease.goal(), crate::tuning::SHIPPED_WORK_POSE);
            }
        }

        assert!(reloading_ticks > RAISE as usize, "the reload ran");
        hold(&mut sim, &idle(), 2 * PRONE_TICKS);
        assert_eq!(sim.held_pose(), prone_ready);
    }

    #[test]
    fn a_check_while_lowered_prone_starts_back_to_prone_low_ready_at_three_quarters() {
        let mut config = carrying_config(vec![]);
        config.check_ticks = 40;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        sim.tick(&prone_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
        let mut sim = lowered(sim);
        let prone_ready = crate::tuning::low_ready_for(Posture::Prone);
        let mut seen = Vec::new();

        for command in std::iter::once(SearchlightCommand {
            check: true,
            ..idle()
        })
        .chain([idle(); 70])
        {
            sim.tick(&command, DT);
            seen.push((sim.held_pose(), sim.check_view()));
        }

        let start = seen
            .iter()
            .position(|(_, view)| view.is_some_and(|view| view.elapsed * 4 >= view.ticks * 3))
            .expect("the check passes three quarters");
        assert_eq!(seen[start - 1].0, crate::tuning::SHIPPED_WORK_POSE);
        let goal = seen[start + crate::tuning::WORK_LOWER_TICKS as usize].0;
        assert_eq!(
            goal, prone_ready,
            "the rifle is on prone low-ready in 15 ticks"
        );
        assert_ne!(
            seen[start + 5].0,
            prone_ready,
            "the move takes its 15 ticks, not fewer"
        );
    }
}

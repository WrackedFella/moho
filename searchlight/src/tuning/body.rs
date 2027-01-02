//! The shipped bodies: the character capsule, where rounds converge, the held body and the
//! player's attribute sheet.

use glam::Vec3;
use moho_physics::{CharacterBody, Hull, HullShape, Stature};
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::held_pose::HeldPose;

/// The player's and every target's body: Source's 0.81 m wide, 1.83 m tall capsule, eye at
/// 1.63 m.
pub const SHIPPED_BODY: CharacterBody = CharacterBody {
    standing: Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.405,
            length: 1.83,
        },
        eye_height: 1.63,
    },
    crouched: Some(Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.405,
            length: 1.15,
        },
        eye_height: 1.05,
    }),
    // Lying: the hull's length is along the facing, so it is 0.5 m tall and the eye is 0.35 m up.
    prone: Some(Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.25,
            length: 1.8,
        },
        eye_height: 0.35,
    }),
    lean: moho_physics::Lean {
        upright: moho_physics::LeanReach {
            distance: 0.0,
            roll: 0.0,
        },
        prone: moho_physics::LeanReach {
            distance: 0.0,
            roll: 0.0,
        },
        head_radius: 0.0,
    },
};

/// Where the player's rounds aim: at the crosshair ray's first hit, at least 1 m out, else at 100 m
/// (the zeroing distance, until scopes exist).
pub const SHIPPED_CONVERGENCE: Convergence = Convergence {
    min: 1.0,
    fallback: 100.0,
};

/// The body the player sees: it walks from 0.3 m/s, changes gait clip once the speed is 0.15 m/s
/// past a band edge, plays a clip at up to 1.6 times (or down to 1/1.6 of) its rate, pitches with
/// the view up to 45 degrees either way, and stands with its head bone 0.10 m behind the eye.
/// Crouched the hold sits where it does standing under the eye; prone it sits 0.02 m higher, so the
/// magazine clears the floor.
pub const SHIPPED_HELD_BODY: HeldBodyTuning = HeldBodyTuning {
    walk_from: 0.3,
    band_margin: 0.15,
    stretch: 1.6,
    up_limit: 45.0_f32.to_radians(),
    down_limit: 45.0_f32.to_radians(),
    eye_ahead: 0.10,
    crouch_lift: 0.0,
    prone_lift: 0.02,
};

/// How much of the clip's chest swing a body keeps while its rifle is raised: a tenth, so the
/// rifle hangs steady from the shoulder while the legs and hips carry the movement.
pub const SHIPPED_CHEST_SHARE: f32 = 0.1;

/// The fastest the surface height an elbow rests on may drop, in metres per second: a fall of 5 cm
/// takes a tenth of a second, a rise is followed at once.
pub const SHIPPED_ELBOW_DROP_SPEED: f32 = 0.5;

/// The direction an elbow closes toward, in the character's frame (+Y up, +Z ahead), as parts of
/// an unnormalised vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ElbowRest {
    /// The part away from the body's middle.
    pub outward: f32,
    /// The part toward the floor.
    pub down: f32,
    /// The part ahead.
    pub forward: f32,
    /// Whether an elbow keeps its side as the hand moves, carried along with the arm from
    /// [`SHIPPED_ELBOW_REFERENCE`]; off, the side is the rest direction's part square to the
    /// shoulder-to-wrist line alone, which has none where that line runs along it.
    pub carries_side: bool,
}

impl ElbowRest {
    /// The unit reference arm direction an arm on `side` carries its elbow's side from, in the
    /// character's frame; `None` where this rest direction does not carry the side.
    #[must_use]
    pub fn carried_from(self, side: f32) -> Option<Vec3> {
        self.carries_side
            .then(|| SHIPPED_ELBOW_REFERENCE.direction(side))
    }

    /// The direction for an arm whose outward side is `side` along X (+1 or -1).
    #[must_use]
    pub fn direction(self, side: f32) -> Vec3 {
        Vec3::new(side * self.outward, -self.down, self.forward)
    }

    /// This direction `fraction` of the way to `other`, part by part.
    #[must_use]
    pub fn lerp(self, other: Self, fraction: f32) -> Self {
        let part = |from: f32, to: f32| from + (to - from) * fraction;
        Self {
            outward: part(self.outward, other.outward),
            down: part(self.down, other.down),
            forward: part(self.forward, other.forward),
            carries_side: self.carries_side && other.carries_side,
        }
    }
}

/// Where the elbows close to: outward 0.05, down 1, forward 0.25. It does not turn with the view.
/// More outward brings the right arm into a crouched player's camera when they lean left and look
/// steeply down, an inward part flips a prone elbow to the other side of the arm as the view turns,
/// and with no forward part the left elbow flips over most of the pitch range. The standing and the
/// prone body ship this one; the crouched body ships [`SHIPPED_CROUCHED_ELBOW_REST`].
pub const SHIPPED_ELBOW_REST: ElbowRest = ElbowRest {
    outward: 0.05,
    down: 1.0,
    forward: 0.25,
    carries_side: true,
};

/// [`SHIPPED_ELBOW_REST`] for the prone body, which keeps the side of the rest direction alone: its
/// arms reach ahead and up, where the reference arm direction flips elbows or moves them up to
/// 28 cm from where they are.
pub const SHIPPED_PRONE_ELBOW_REST: ElbowRest = ElbowRest {
    carries_side: false,
    ..SHIPPED_ELBOW_REST
};

/// The arm direction an elbow's side is carried from, as parts of an unnormalised vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ElbowReference {
    /// The part toward the body's middle.
    pub inward: f32,
    /// The part toward the floor.
    pub down: f32,
    /// The part ahead.
    pub forward: f32,
}

impl ElbowReference {
    /// The unit direction for an arm whose outward side is `side` along X (+1 or -1).
    #[must_use]
    pub fn direction(self, side: f32) -> Vec3 {
        Vec3::new(-side * self.inward, -self.down, self.forward).normalize()
    }
}

/// Inward 0.7, down 1, forward 0.7. Less inward or more forward lifts an elbow up to 13 cm above
/// the shoulder-to-hand line when looking steeply down.
pub const SHIPPED_ELBOW_REFERENCE: ElbowReference = ElbowReference {
    inward: 0.7,
    down: 1.0,
    forward: 0.7,
};

/// Where a crouched player's elbows close to: outward -0.1, down 1, forward -0.1. With the shared
/// value the right arm comes into the camera when the player leans left by 70 % or more with the
/// rifle half lowered or lower and looks 81 to 88 degrees down.
pub const SHIPPED_CROUCHED_ELBOW_REST: ElbowRest = ElbowRest {
    outward: -0.1,
    down: 1.0,
    forward: -0.1,
    carries_side: true,
};

/// How far a wrist bends to fit the rifle. Presentation only (ADR-0011): nothing in the sim reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WristBend {
    /// The share of the angle between the forearm and the grip the wrist keeps; the forearm swings
    /// for the rest.
    pub share: f32,
    /// The most, in degrees, the wrist keeps.
    pub limit_degrees: f32,
    /// How far, in metres, a grip is from its shoulder at and beyond which the rule is in full.
    pub full_from: f32,
    /// How far, in metres, a grip is from its shoulder at and under which the rule is gone; the
    /// rule fades in between.
    pub gone_at: f32,
    /// The nearest, in metres, a hold point is to its wrist for the rule to act on that hand.
    pub hold_least: f32,
    /// The furthest, in metres, a hold point is from its wrist for the rule to act on that hand.
    pub hold_most: f32,
}

impl WristBend {
    /// Whether a hold point `length` metres from its wrist is at a hand's own length, between
    /// [`Self::hold_least`] and [`Self::hold_most`] inclusive, so the rule acts on that hand.
    #[must_use]
    pub fn holds_at_hand_length(&self, length: f32) -> bool {
        (self.hold_least..=self.hold_most).contains(&length)
    }
}

/// A third of the angle and at most 15 degrees, in full with the grip 16 cm or more from the
/// shoulder and gone at 10 cm, on a hand that holds between 1 mm and 10 cm from its wrist. Closer
/// than 10 cm the hand is at the armpit and no arm can meet the limit; a hold point further than
/// 10 cm from the wrist is not a hand's own length, and swinging it would put the wrist in the floor.
pub const SHIPPED_WRIST_BEND: WristBend = WristBend {
    share: 1.0 / 3.0,
    limit_degrees: 15.0,
    full_from: 0.16,
    gone_at: 0.10,
    hold_least: 0.001,
    hold_most: 0.10,
};

/// How the drawn body is posed for a low stance: a stock clip held still, its back raised until
/// the head bone reaches the eye.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowStance {
    /// The clip the body is held in, at time 0.
    pub clip: &'static str,
    /// How far the back is raised, in radians, shared over the spine bones the body has.
    pub back_tilt: f32,
    /// The chest turn in radians as `Animator::set_aim_yaw` takes it, past the clip's own.
    pub chest_turn: f32,
    /// How far under the eye the head bone sits, in metres.
    pub head_under_eye: f32,
    /// How far further back than its standing place the rifle sits, in metres, in the view's frame.
    pub rifle_back: f32,
    /// Whether the observer lowers the body until its lowest skin is on the floor. When not, the
    /// body takes the drawn yaw and feet with nothing added.
    pub on_sole: bool,
    /// The least height above the feet, in metres, the left hand's target is held at; `None` for no
    /// floor clamp.
    pub hand_floor: Option<f32>,
    /// The direction the elbows close toward in this stance.
    pub elbow_rest: ElbowRest,
}

/// The body drawn crouched: `crouch_idle` with the back raised 35 degrees and the chest turned
/// 31 degrees to put the left shoulder forward, the head bone 3.2 cm under the eye and the rifle
/// 5 cm further back.
pub const SHIPPED_LOW_STANCE: LowStance = LowStance {
    clip: "crouch_idle",
    back_tilt: 35.0_f32.to_radians(),
    chest_turn: -31.0_f32.to_radians(),
    head_under_eye: 0.032,
    rifle_back: 0.05,
    on_sole: true,
    hand_floor: None,
    elbow_rest: SHIPPED_CROUCHED_ELBOW_REST,
};

/// The body drawn lying prone: `prone_idle` with the back raised 6 degrees and the chest turned
/// 25 degrees, the head bone 2.0 cm under the eye and the rifle 6 cm further back. The left hand's
/// target is never lower than 5 cm above the feet's level.
pub const SHIPPED_PRONE_STANCE: LowStance = LowStance {
    clip: "prone_idle",
    back_tilt: 6.0_f32.to_radians(),
    chest_turn: -25.0_f32.to_radians(),
    head_under_eye: 0.02,
    rifle_back: 0.06,
    on_sole: false,
    hand_floor: Some(0.05),
    elbow_rest: SHIPPED_PRONE_ELBOW_REST,
};

/// The low stance a body drawn in `posture` is posed in; `None` for the standing body.
#[must_use]
pub const fn low_stance_for(posture: Posture) -> Option<&'static LowStance> {
    match posture {
        Posture::Standing => None,
        Posture::Crouched => Some(&SHIPPED_LOW_STANCE),
        Posture::Prone => Some(&SHIPPED_PRONE_STANCE),
    }
}

/// Where the prone player's rifle sits at low-ready: 6.5 cm lower and 2 cm back (8 cm with the
/// stance's 6 cm), turned 1 degree muzzle down and 12 degrees muzzle left, and canted 42 degrees,
/// which keeps the magazine off the floor.
pub const SHIPPED_PRONE_LOW_READY: HeldPose = HeldPose {
    down: 0.065,
    back: 0.02,
    side: 0.0,
    pitch: 1.0_f32.to_radians(),
    yaw: 12.0_f32.to_radians(),
    roll: 42.0_f32.to_radians(),
};

/// The low-ready pose of the rifle for a body drawn in `posture`: the prone one lying down, the
/// shipped one standing and crouched.
#[must_use]
pub const fn low_ready_for(posture: Posture) -> HeldPose {
    match posture {
        Posture::Standing | Posture::Crouched => SHIPPED_LOW_READY,
        Posture::Prone => SHIPPED_PRONE_LOW_READY,
    }
}

/// Where the standing player's rifle sits at low-ready: 7 cm lower and 4 cm back, turned 19 degrees
/// muzzle down and 10 degrees muzzle left, and canted 15 degrees with its top toward the left arm.
pub const SHIPPED_LOW_READY: HeldPose = HeldPose {
    down: 0.07,
    back: 0.04,
    side: 0.0,
    pitch: 19.0_f32.to_radians(),
    yaw: 10.0_f32.to_radians(),
    roll: 15.0_f32.to_radians(),
};

/// Where the sprinting player's rifle sits: 7 cm lower, turned 20 degrees muzzle down and 30
/// degrees muzzle left, across the body and still in view.
pub const SHIPPED_SPRINT_POSE: HeldPose = HeldPose {
    down: 0.07,
    back: 0.0,
    side: 0.0,
    pitch: 20.0_f32.to_radians(),
    yaw: 30.0_f32.to_radians(),
    roll: 0.0,
};

/// Where the rifle sits while a reload's remove or seat stage or a magazine check runs: 7.5 cm
/// higher and 4.5 cm to the right of shouldered, the muzzle 21 degrees up and the top tipped 30
/// degrees to the right, so the magazine well and the handguard are in view.
pub const SHIPPED_WORK_POSE: HeldPose = HeldPose {
    down: -0.075,
    back: 0.0,
    side: -0.045,
    pitch: -21.0_f32.to_radians(),
    yaw: 0.0,
    roll: -30.0_f32.to_radians(),
};

/// Where the standing and the crouched player's rifle sits while a reload's charge stage runs:
/// 2 cm lower, 12 cm further out and 2 cm to the left of shouldered, the muzzle 37 degrees down and
/// the top tipped 12 degrees to the left, so the charging handle and the pull are on screen.
pub const SHIPPED_CHARGE_POSE: HeldPose = HeldPose {
    down: 0.02,
    back: -0.12,
    side: 0.02,
    pitch: 37.0_f32.to_radians(),
    yaw: 0.0,
    roll: 12.0_f32.to_radians(),
};

/// Where the prone player's rifle sits while the charge stage runs: 2 cm higher, 16 cm further out
/// and 3 cm to the right of shouldered, the muzzle 25 degrees down and the top tipped 45 degrees
/// to the left. The standing charge pose puts the magazine into the floor.
pub const SHIPPED_PRONE_CHARGE_POSE: HeldPose = HeldPose {
    down: -0.02,
    back: -0.16,
    side: -0.03,
    pitch: 25.0_f32.to_radians(),
    yaw: 0.0,
    roll: 45.0_f32.to_radians(),
};

/// The charge pose of the rifle for a body drawn in `posture`: the prone one lying down, the
/// shipped one standing and crouched.
#[must_use]
pub const fn charge_pose_for(posture: Posture) -> HeldPose {
    match posture {
        Posture::Standing | Posture::Crouched => SHIPPED_CHARGE_POSE,
        Posture::Prone => SHIPPED_PRONE_CHARGE_POSE,
    }
}

/// The ticks the rifle takes to go back to shouldered from 0.75 of the charge stage or of the
/// magazine check.
pub const WORK_RETURN_TICKS: u32 = 9;

/// The ticks the rifle takes to go to low-ready or the sprint pose when work ends or is cut.
pub const WORK_LOWER_TICKS: u32 = 15;

/// The player's attribute sheet as `content/player.toml` ships it, for a config built with no
/// content roots at hand.
pub const SHIPPED_PLAYER: PlayerDef = PlayerDef {
    strength: 10.0,
    carry_capacity_per_strength: 3.0,
    movement_speed: 1.0,
    stamina_pool: 5.0,
    recovery_per_second: 1.0,
    restart_fraction: 0.25,
    slowed_scale: 0.7,
    thresholds: LoadThresholds {
        slowed: 0.6,
        no_sprint: 0.8,
        cannot_move: 1.0,
    },
};

/// How many ticks the rifle takes to lower and to raise, as `content/carry.toml` ships them.
pub const SHIPPED_CARRY: CarryTuning = CarryTuning {
    lower_ticks: 9,
    raise_ticks: 15,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::SearchlightCommand;
    use crate::sim::SearchlightSim;
    use crate::test_support::{DT, arena_with};
    use crate::tuning::config::tests::shipped_config;
    use crate::tuning::shipped;
    use glam::Vec3;
    use moho_core::content::ContentRoots;

    #[test]
    fn the_shipped_convergence_is_a_1_m_floor_and_a_100_m_fallback() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");

        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");

        assert_eq!(
            config.convergence,
            searchlight_rules::Convergence {
                min: 1.0,
                fallback: 100.0
            }
        );
    }

    #[test]
    fn the_shipped_standing_body_is_sources_0_81_m_wide_1_83_m_tall_capsule_with_its_eye_at_1_63_m()
    {
        let config = shipped_config();

        assert_eq!(
            config.character_body,
            CharacterBody {
                standing: Stature {
                    hull: Hull {
                        shape: HullShape::Capsule,
                        radius: 0.405,
                        length: 1.83,
                    },
                    eye_height: 1.63,
                },
                crouched: config.character_body.crouched,
                prone: config.character_body.prone,
                lean: moho_physics::Lean::default(),
            }
        );
    }

    #[test]
    fn the_player_and_a_target_settle_on_a_flat_floor_at_the_shipped_heights() {
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -10.0),
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut sim = SearchlightSim::start(arena, shipped_config());

        for _ in 0..90 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        let player = sim.player();
        let target = sim.enemy_state(0).expect("the enemy is alive");
        assert!(player.grounded, "{player:?}");
        assert!((player.position.y - 0.915).abs() < 0.03, "{player:?}");
        assert!(
            (sim.player_eye().y - 1.63).abs() < 0.03,
            "the player's eye is 1.63 m above the floor, got {}",
            sim.player_eye().y
        );
        assert!((target.position.y - 0.915).abs() < 0.03, "{target:?}");
    }

    #[test]
    fn the_shipped_body_crouches_to_a_1_15_m_capsule_with_its_eye_at_1_05_m() {
        let config = shipped_config();

        assert_eq!(
            config.character_body.crouched,
            Some(Stature {
                hull: Hull {
                    shape: HullShape::Capsule,
                    radius: 0.405,
                    length: 1.15,
                },
                eye_height: 1.05,
            })
        );
    }
}

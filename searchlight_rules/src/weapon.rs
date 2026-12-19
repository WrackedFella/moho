//! The rifle's tunable numbers, as a definition a content file can supply.

use crate::item::MagazineWell;
use crate::muzzle::MuzzleOffset;
use serde::Deserialize;
use thiserror::Error;

/// Why a muzzle velocity factor was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum VelocityFactorError {
    /// Not a number, infinite, zero or negative.
    #[error("muzzle_velocity_factor must be finite and above 0, got {0}")]
    NotPositive(f32),
}

/// How much a barrel scales the speed its rounds leave at; finite and above 0.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "f32")]
pub struct VelocityFactor(f32);

impl Default for VelocityFactor {
    /// A barrel that leaves the round's own velocity.
    fn default() -> Self {
        Self(1.0)
    }
}

impl VelocityFactor {
    /// The factor, always finite and above 0.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }
}

impl TryFrom<f32> for VelocityFactor {
    type Error = VelocityFactorError;

    fn try_from(factor: f32) -> Result<Self, Self::Error> {
        if factor.is_finite() && factor > 0.0 {
            Ok(Self(factor))
        } else {
            Err(VelocityFactorError::NotPositive(factor))
        }
    }
}

/// Why a check look point was refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
#[non_exhaustive]
pub enum CheckLookAtError {
    /// Not a number, infinite, or outside 0 to 1.
    #[error("check_look_at must be a fraction from 0 to 1, got {0}")]
    OutOfRange(f32),
}

/// The fraction of a magazine check at which the player looks at the magazine; from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "f32")]
pub struct CheckLookAt(f32);

impl CheckLookAt {
    /// The fraction, always from 0 to 1.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0
    }
}

impl TryFrom<f32> for CheckLookAt {
    type Error = CheckLookAtError;

    fn try_from(fraction: f32) -> Result<Self, Self::Error> {
        Ok(Self(fraction))
    }
}

/// How a trigger pull becomes shots, named by id in definition files.
///
/// The snake_case id is the file's contract, so code may resolve ids to behaviour
/// however it likes without changing the schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FireBehaviour {
    /// One shot per pull.
    SemiAuto,
    /// Fires every time the cooldown allows while the trigger is held.
    FullAuto,
}

/// The kind of weapon slot a weapon is worn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeaponSlotKind {
    /// A primary or secondary slot.
    #[default]
    LongGun,
    /// The sidearm slot.
    Sidearm,
}

/// The rifle's definition. A misspelt field is refused, not ignored.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FirearmDef {
    /// The kind of slot the weapon is worn in.
    pub slot: WeaponSlotKind,
    /// Ticks drawing the weapon takes after a switch to it.
    pub draw_ticks: u32,
    /// Whether the weapon is held in one hand (data only; GDD §9 Q24 decides its effect).
    #[serde(default)]
    pub one_handed: bool,
    /// The magazine well the weapon takes.
    pub well: MagazineWell,
    /// How a pull becomes shots.
    pub fire: FireBehaviour,
    /// Ticks between one shot and the next allowed pull.
    pub cooldown_ticks: u32,
    /// Ticks to take the old magazine out.
    pub remove_ticks: u32,
    /// Ticks to seat a new magazine.
    pub seat_ticks: u32,
    /// Ticks charging the rifle takes, when the chamber is empty.
    pub charge_ticks: u32,
    /// Ticks a magazine check takes.
    pub check_ticks: u32,
    /// The fraction of the check at which the player looks at the magazine.
    pub check_look_at: CheckLookAt,
    /// How much the barrel scales the speed rounds leave at; 1.0 when absent.
    #[serde(default)]
    pub muzzle_velocity_factor: VelocityFactor,
    /// Where the muzzle sits from the eye.
    pub muzzle: MuzzleOffset,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::MagazineWell;
    use serde_json::json;

    fn valid() -> serde_json::Value {
        json!({
            "well": "rifle",
            "slot": "long_gun",
            "draw_ticks": 0,
            "fire": "semi_auto",
            "cooldown_ticks": 6,
            "remove_ticks": 45,
            "seat_ticks": 75,
            "muzzle": { "side": 0.10, "down": 0.29, "forward": 0.87 },
            "charge_ticks": 30,
            "check_ticks": 54,
            "check_look_at": 0.6
        })
    }

    #[test]
    fn a_valid_rifle_deserializes_with_semi_auto_fire() {
        let rifle: FirearmDef = serde_json::from_value(valid()).unwrap();

        assert_eq!(
            rifle,
            FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("rifle"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: MuzzleOffset::new(0.10, 0.29, 0.87).unwrap(),
            }
        );
    }

    #[test]
    fn full_auto_deserializes() {
        let mut value = valid();
        value["fire"] = json!("full_auto");

        let smg: FirearmDef = serde_json::from_value(value).unwrap();

        assert_eq!(smg.fire, FireBehaviour::FullAuto);
    }

    fn with_muzzle(muzzle: serde_json::Value) -> serde_json::Value {
        let mut value = valid();
        value["muzzle"] = muzzle;
        value
    }

    #[test]
    fn a_rifle_with_a_muzzle_keeps_it() {
        let rifle: FirearmDef = serde_json::from_value(with_muzzle(
            json!({ "side": 0.15, "down": 0.12, "forward": 0.6 }),
        ))
        .unwrap();

        assert_eq!(rifle.muzzle, MuzzleOffset::new(0.15, 0.12, 0.6).unwrap());
    }

    #[test]
    fn a_rifle_without_a_muzzle_is_refused() {
        let value = with_muzzle(json!({ "side": 0.15, "down": 0.12, "forward": 0.6 }));
        let mut without = value.clone();
        without.as_object_mut().unwrap().remove("muzzle");

        let error = serde_json::from_value::<FirearmDef>(without)
            .expect_err("a rifle must say where its muzzle is");

        assert!(error.to_string().contains("muzzle"), "{error}");
        assert!(serde_json::from_value::<FirearmDef>(value).is_ok());
    }

    #[test]
    fn a_rifle_with_an_out_of_range_muzzle_is_refused_naming_the_field() {
        let error = serde_json::from_value::<FirearmDef>(with_muzzle(
            json!({ "side": 0.15, "down": 9.0, "forward": 0.6 }),
        ))
        .expect_err("9 m below the eye is out of range");

        assert!(error.to_string().contains("down"), "{error}");
    }

    #[test]
    fn a_rifle_with_a_muzzle_missing_a_distance_is_refused_naming_it() {
        let error = serde_json::from_value::<FirearmDef>(with_muzzle(
            json!({ "side": 0.15, "forward": 0.6 }),
        ))
        .expect_err("a muzzle names all three distances");

        assert!(error.to_string().contains("down"), "{error}");
    }

    fn with_factor(factor: serde_json::Value) -> serde_json::Value {
        let mut value = valid();
        value["muzzle_velocity_factor"] = factor;
        value
    }

    #[test]
    fn a_rifle_with_no_muzzle_velocity_factor_has_a_factor_of_1() {
        let rifle: FirearmDef = serde_json::from_value(valid()).unwrap();

        assert_eq!(rifle.muzzle_velocity_factor.get(), 1.0);
    }

    #[test]
    fn a_rifle_with_a_muzzle_velocity_factor_keeps_it() {
        let short: FirearmDef = serde_json::from_value(with_factor(json!(0.8))).unwrap();
        let long: FirearmDef = serde_json::from_value(with_factor(json!(1.1))).unwrap();

        assert_eq!(short.muzzle_velocity_factor.get(), 0.8);
        assert_eq!(long.muzzle_velocity_factor.get(), 1.1);
    }

    #[test]
    fn a_rifle_with_a_zero_or_negative_muzzle_velocity_factor_is_refused_naming_the_field() {
        for factor in [json!(0), json!(0.0), json!(-0.8), json!(-1)] {
            let error = serde_json::from_value::<FirearmDef>(with_factor(factor.clone()))
                .expect_err("a factor of zero or less is refused");

            assert!(
                error.to_string().contains("muzzle_velocity_factor"),
                "{factor}: {error}"
            );
        }
    }

    #[test]
    fn a_velocity_factor_that_is_not_finite_and_above_zero_is_refused_naming_the_field() {
        let refused = [
            0.0,
            -0.0,
            -f32::MIN_POSITIVE,
            -1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ];
        for factor in refused {
            let error = VelocityFactor::try_from(factor).expect_err("not a valid factor");

            assert!(
                error.to_string().contains("muzzle_velocity_factor"),
                "{factor}: {error}"
            );
        }
    }

    #[test]
    fn a_velocity_factor_accepts_any_finite_positive_value() {
        for factor in [f32::MIN_POSITIVE, 0.8, 1.0, 1.1, 250.0] {
            let accepted = VelocityFactor::try_from(factor).expect("a positive finite factor");

            assert_eq!(accepted.get(), factor);
        }
    }

    #[test]
    fn a_rifle_that_still_names_a_range_is_refused() {
        let mut value = valid();
        value["range"] = json!(100.0);

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("range"), "{error}");
    }

    #[test]
    fn a_rifle_that_still_names_damage_is_refused() {
        let value = json!({
            "well": "rifle",
            "damage": 30,
            "fire": "semi_auto",
            "cooldown_ticks": 6,
            "remove_ticks": 45,
            "seat_ticks": 75,
            "charge_ticks": 30
        });

        let error = serde_json::from_value::<FirearmDef>(value)
            .expect_err("damage belongs to the round, not the weapon");

        assert!(error.to_string().contains("damage"), "{error}");
    }

    #[test]
    fn a_rifle_without_charge_ticks_is_refused() {
        let mut value = valid();
        value.as_object_mut().unwrap().remove("charge_ticks");

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("charge_ticks"), "{error}");
    }

    #[test]
    fn a_rifle_without_remove_or_seat_ticks_is_refused_naming_the_field() {
        for field in ["remove_ticks", "seat_ticks"] {
            let mut value = valid();
            value.as_object_mut().unwrap().remove(field);

            let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

            assert!(error.to_string().contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn a_rifle_without_check_ticks_or_a_look_point_is_refused_naming_the_field() {
        for field in ["check_ticks", "check_look_at"] {
            let mut value = valid();
            value.as_object_mut().unwrap().remove(field);

            let error = serde_json::from_value::<FirearmDef>(value)
                .expect_err("a rifle says how long its check takes and when it looks");

            assert!(error.to_string().contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn a_rifle_keeps_its_check_ticks_and_look_point() {
        let mut value = valid();
        value["check_ticks"] = json!(20);
        value["check_look_at"] = json!(0.25);

        let rifle: FirearmDef = serde_json::from_value(value).unwrap();

        assert_eq!(rifle.check_ticks, 20);
        assert_eq!(rifle.check_look_at.get(), 0.25);
    }

    #[test]
    fn a_look_point_outside_zero_to_one_is_refused_naming_the_field() {
        for look_at in [json!(1.01), json!(-0.01), json!(2), json!(-1)] {
            let mut value = valid();
            value["check_look_at"] = look_at.clone();

            let error = serde_json::from_value::<FirearmDef>(value)
                .expect_err("a fraction of the check is from 0 to 1");

            assert!(
                error.to_string().contains("check_look_at"),
                "{look_at}: {error}"
            );
        }
    }

    #[test]
    fn a_look_point_that_is_not_finite_is_refused_naming_the_field() {
        for fraction in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let error = CheckLookAt::try_from(fraction).expect_err("not a fraction");

            assert!(
                error.to_string().contains("check_look_at"),
                "{fraction}: {error}"
            );
        }
    }

    #[test]
    fn a_look_point_accepts_the_ends_and_anything_between() {
        for fraction in [0.0, f32::MIN_POSITIVE, 0.6, 1.0] {
            let accepted = CheckLookAt::try_from(fraction).expect("a fraction from 0 to 1");

            assert_eq!(accepted.get(), fraction);
        }
    }

    #[test]
    fn a_look_point_just_outside_the_ends_is_refused() {
        for fraction in [-f32::MIN_POSITIVE, -0.001, 1.001] {
            assert!(CheckLookAt::try_from(fraction).is_err(), "{fraction}");
        }
    }

    #[test]
    fn a_rifle_that_still_names_one_reload_time_is_refused() {
        let mut value = valid();
        value["reload_ticks"] = json!(120);

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("reload_ticks"), "{error}");
    }

    #[test]
    fn a_rifle_without_a_magazine_well_is_refused() {
        let mut value = valid();
        value.as_object_mut().unwrap().remove("well");

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("well"), "{error}");
    }

    #[test]
    fn a_rifle_that_still_names_a_magazine_capacity_is_refused() {
        let mut value = valid();
        value["magazine_capacity"] = json!(30);

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("magazine_capacity"), "{error}");
    }

    #[test]
    fn an_unknown_fire_behaviour_is_refused() {
        let mut value = valid();
        value["fire"] = json!("burst");

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("burst"), "{error}");
    }

    #[test]
    fn an_unknown_rifle_field_is_refused() {
        let mut value = valid();
        value["dammage"] = json!(20);

        let error = serde_json::from_value::<FirearmDef>(value).unwrap_err();

        assert!(error.to_string().contains("dammage"), "{error}");
    }
}

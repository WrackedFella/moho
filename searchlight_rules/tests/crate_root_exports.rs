//! The crate root and its prelude name the rules types a consumer needs.

use searchlight_rules::{MIN_SPEED, RoundSpec, RoundSpecError};

fn refusal_text(muzzle_velocity: f32) -> String {
    let section = serde_json::json!({
        "caliber": "5.56x45", "muzzle_velocity": muzzle_velocity, "drag": 1.0, "damage": 30,
        "box_size": 30,
    });

    serde_json::from_value::<RoundSpec>(section)
        .expect_err("a muzzle velocity below the minimum speed is refused")
        .to_string()
}

#[test]
fn round_spec_below_min_speed_is_refused_with_the_root_muzzle_velocity_error() {
    let below = MIN_SPEED - 1.0;

    let text = refusal_text(below);

    assert!(
        text.contains(&RoundSpecError::MuzzleVelocity(below).to_string()),
        "{text}"
    );
}

#[test]
fn round_spec_error_is_the_same_type_through_the_root_and_the_prelude() {
    let through_root = RoundSpecError::MuzzleVelocity(1.0);
    let through_prelude = searchlight_rules::prelude::RoundSpecError::MuzzleVelocity(1.0);

    assert_eq!(through_root, through_prelude);
}

#[test]
fn prelude_names_the_min_speed_the_root_names() {
    assert_eq!(searchlight_rules::prelude::MIN_SPEED, MIN_SPEED);
}

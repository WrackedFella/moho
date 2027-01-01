//! The ladder's geometry: where a climber heads, and which markers make a ladder.

use std::f32::consts::FRAC_PI_2;

use glam::{Quat, Vec3};

use super::*;
use crate::test_support::level_marker;

/// The tuning the design fixes.
const TUNING: LadderTuning = LadderTuning {
    climb_speed: 1.5,
    standoff: 0.55,
    landing: 0.5,
    top_rest: 1.0,
    reach: 1.2,
    view_cos: 0.5,
};

/// Metres between two points that count as the same.
const SAME: f32 = 1e-3;

const FOOT: Vec3 = Vec3::new(2.0, 0.5, 3.0);
const HEIGHT: f32 = 4.0;
/// The platform's height: the foot's and the ladder's.
const PLATFORM: f32 = 4.5;
/// Where the climb line stands: `standoff` out from the foot, along +X.
const LINE_X: f32 = 2.55;
const LINE_Z: f32 = 3.0;
/// The height of the highest rung the feet rest on.
const REST: f32 = PLATFORM - 1.0;
/// The landing's place along +X: `landing` past the edge.
const LANDING_X: f32 = 1.5;

fn ladder() -> Ladder {
    Ladder::new(FOOT, Vec3::X, HEIGHT).expect("a 4 m level ladder")
}

/// What one cell of the table expects of the point to head for.
enum Expect {
    /// Exactly this point.
    At(Vec3),
    /// On the climb line, above the feet.
    UpTheLine,
    /// On the climb line, below the feet.
    DownTheLine,
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= SAME
}

fn on_the_line(point: Vec3) -> bool {
    near(point.x, LINE_X) && near(point.z, LINE_Z)
}

#[test]
fn heading_follows_the_table() {
    let on_line = |y: f32| Vec3::new(LINE_X, y, LINE_Z);
    let over_the_platform = Vec3::new(1.8, PLATFORM, LINE_Z);
    let cells = [
        (
            "below the rest, up",
            on_line(2.0),
            Want::Up,
            Expect::UpTheLine,
        ),
        (
            "below the rest, hold",
            on_line(2.0),
            Want::Hold,
            Expect::At(on_line(2.0)),
        ),
        (
            "below the rest, down",
            on_line(2.0),
            Want::Down,
            Expect::DownTheLine,
        ),
        (
            "past the rest, up",
            on_line(4.0),
            Want::Up,
            Expect::UpTheLine,
        ),
        (
            "5 mm under the platform, up: across to the landing, level",
            on_line(PLATFORM - 0.005),
            Want::Up,
            Expect::At(Vec3::new(LANDING_X, PLATFORM - 0.005, LINE_Z)),
        ),
        (
            "2 cm under the platform, up: still up the line",
            on_line(PLATFORM - 0.02),
            Want::Up,
            Expect::UpTheLine,
        ),
        (
            "6 cm over the platform, up: across to the landing, level",
            on_line(PLATFORM + 0.06),
            Want::Up,
            Expect::At(Vec3::new(LANDING_X, PLATFORM + 0.06, LINE_Z)),
        ),
        (
            "past the rest, hold on the line: down to the highest rung",
            on_line(4.0),
            Want::Hold,
            Expect::At(on_line(REST)),
        ),
        (
            "past the rest, hold over the platform: back over the line, level",
            over_the_platform,
            Want::Hold,
            Expect::At(on_line(PLATFORM)),
        ),
        (
            "past the rest, down over the platform: back over the line, level",
            over_the_platform,
            Want::Down,
            Expect::At(on_line(PLATFORM)),
        ),
        (
            "past the rest, down on the line: down the line",
            on_line(4.0),
            Want::Down,
            Expect::DownTheLine,
        ),
    ];
    let ladder = ladder();

    let mut wrong = Vec::new();
    for (name, feet, want, expect) in cells {
        let target = ladder.heading(feet, want, &TUNING);
        let right = match expect {
            Expect::At(point) => target.distance(point) <= SAME,
            Expect::UpTheLine => on_the_line(target) && target.y > feet.y + SAME,
            Expect::DownTheLine => on_the_line(target) && target.y < feet.y - SAME,
        };
        if !right {
            wrong.push(format!("{name}: from {feet:?} it heads for {target:?}"));
        }
    }

    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A `ladder_NN` marker named `name` at `position`, turned by `rotation`, with a `height`
/// extra of `height` when there is one.
fn marker(name: &str, rotation: Quat, height: Option<&str>) -> LevelMarker {
    let mut marker = level_marker(name, Vec3::new(3.0, 0.25, -7.0));
    marker.rotation = rotation;
    if let Some(height) = height {
        marker
            .properties
            .insert("height".to_owned(), height.to_owned());
    }
    marker
}

/// The name of the marker an `ArenaError::BadLadder` names, panicking on any other result.
fn refused(result: Result<Ladder, ArenaError>) -> String {
    match result {
        Err(ArenaError::BadLadder { marker }) => marker,
        other => panic!("expected `BadLadder`, got {other:?}"),
    }
}

#[test]
fn a_marker_without_a_usable_height_or_level_facing_is_refused() {
    let level = Quat::IDENTITY;
    let unusable = [
        ("no height", level, None),
        ("not a number", level, Some("tall")),
        ("empty", level, Some("")),
        ("just under the least", level, Some("1.49")),
        ("zero", level, Some("0")),
        ("negative", level, Some("-4")),
        ("NaN", level, Some("NaN")),
        ("infinite", level, Some("inf")),
        ("pitched up", Quat::from_rotation_x(-0.3), Some("4")),
        ("pitched down", Quat::from_rotation_x(0.3), Some("4")),
        ("facing down", Quat::from_rotation_x(FRAC_PI_2), Some("4")),
        ("facing up", Quat::from_rotation_x(-FRAC_PI_2), Some("4")),
    ];

    for (why, rotation, height) in unusable {
        let named = refused(Ladder::from_marker(&marker("ladder_07", rotation, height)));

        assert_eq!(named, "ladder_07", "{why}: names the marker");
    }
}

#[test]
fn a_marker_with_a_height_and_a_level_facing_is_a_ladder_there() {
    let yawed = Quat::from_rotation_y(FRAC_PI_2);
    let rolled = Quat::from_rotation_z(0.7);
    let cases = [
        ("4 m facing +Z", Quat::IDENTITY, "4", 4.0, Vec3::Z),
        ("the least height", Quat::IDENTITY, "1.5", 1.5, Vec3::Z),
        ("a fraction", Quat::IDENTITY, "2.5", 2.5, Vec3::Z),
        ("turned to face +X", yawed, "4", 4.0, Vec3::X),
        ("rolled only: roll is ignored", rolled, "4", 4.0, Vec3::Z),
    ];

    for (why, rotation, height, expected, out) in cases {
        let ladder = Ladder::from_marker(&marker("ladder_00", rotation, Some(height)))
            .unwrap_or_else(|error| panic!("{why}: {error}"));

        assert_eq!(ladder.height(), expected, "{why}: height");
        assert_eq!(ladder.foot(), Vec3::new(3.0, 0.25, -7.0), "{why}: foot");
        assert!(
            ladder.out().distance(out) < 1e-5,
            "{why}: faces {:?}, not {out:?}",
            ladder.out()
        );
    }
}

#[test]
fn a_ladder_built_by_hand_is_held_to_the_same_rules() {
    let foot = Vec3::new(1.0, 0.0, 1.0);

    let refused = [
        ("too short", Ladder::new(foot, Vec3::Z, 1.49)),
        ("no height", Ladder::new(foot, Vec3::Z, f32::NAN)),
        ("facing up", Ladder::new(foot, Vec3::Y, 4.0)),
        ("tilted", Ladder::new(foot, Vec3::new(0.0, 0.5, 1.0), 4.0)),
        ("facing nowhere", Ladder::new(foot, Vec3::ZERO, 4.0)),
    ];
    let made = Ladder::new(foot, Vec3::NEG_Z, 1.5).expect("the least height, level");

    for (why, result) in refused {
        assert_eq!(result, Err(BadLadder), "{why}");
    }
    assert_eq!(
        (made.foot(), made.out(), made.height()),
        (foot, Vec3::NEG_Z, 1.5)
    );
}

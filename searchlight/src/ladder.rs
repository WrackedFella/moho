//! Ladders: the geometry of one and the rule for where a climber heads along it.
//!
//! A climber's way is a path of three stretches: the climb line in front of the rungs, a short
//! rise past the platform's edge, and a level step onto the platform. Every tick the sim heads
//! for one point of it, and the engine's own collision does the blocking.

use glam::Vec3;
use moho_level::LevelMarker;

use crate::arena::{ArenaError, number_extra};
use crate::brain::flat_distance;

/// The fewest metres a ladder may be tall.
const LEAST_HEIGHT: f32 = 1.5;
/// How far off level a ladder's facing may be, as the vertical part of its unit direction.
const LEVEL_TOLERANCE: f32 = 1e-3;
/// How far the path rises above the platform so the body clears its edge, in metres.
pub const EDGE_CLEARANCE: f32 = 0.06;
/// The speed a player pushes off a ladder with, level along the view, in metres a second.
pub const PUSH_SPEED: f32 = 3.0;
/// How far under the platform's height the climb may turn to the landing, in metres.
pub const ACROSS_WITHIN: f32 = 0.01;
/// How far from the climb line, level, a climber still counts as on it, in metres.
const ON_THE_LINE: f32 = 0.02;
/// How far under the foot the way down aims, so a climber meets the floor with speed to spare.
const BELOW_THE_FLOOR: f32 = 1.0;

/// A ladder: the floor point under its rungs, the level direction it faces, and its height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ladder {
    foot: Vec3,
    out: Vec3,
    height: f32,
}

/// Why a ladder cannot be made: its height is not at least 1.5 m, or its facing is not level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a ladder needs a height of at least 1.5 m and a level facing")]
pub struct BadLadder;

/// How a climber moves on a ladder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LadderTuning {
    /// Metres a second along the ladder, before the player's movement speed scales it.
    pub climb_speed: f32,
    /// Metres from the rungs to the body's centre line.
    pub standoff: f32,
    /// Metres past the platform's edge the climber steps to.
    pub landing: f32,
    /// Metres the feet rest below the platform on the highest rung.
    pub top_rest: f32,
    /// Level metres from which a climber can get on.
    pub reach: f32,
    /// The least cosine between the view and the direction to the nearest rung.
    pub view_cos: f32,
}

/// What the climber asks of the ladder this tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Up,
    Hold,
    Down,
}

impl Ladder {
    /// A ladder standing on the floor point `foot`, facing the level direction `out`, `height`
    /// metres tall. Only the direction of `out` counts.
    ///
    /// # Errors
    /// [`BadLadder`] when `height` is not a finite number of at least 1.5, or `out` is not
    /// level.
    pub fn new(foot: Vec3, out: Vec3, height: f32) -> Result<Self, BadLadder> {
        let facing = out.try_normalize().ok_or(BadLadder)?;
        let level = facing.y.abs() <= LEVEL_TOLERANCE;
        if !level || !height.is_finite() || height < LEAST_HEIGHT {
            return Err(BadLadder);
        }
        let out = Vec3::new(facing.x, 0.0, facing.z)
            .try_normalize()
            .ok_or(BadLadder)?;
        Ok(Self { foot, out, height })
    }

    /// The ladder a `ladder_NN` marker declares: at its position, facing its +Z, as tall as its
    /// `height` extra says. Roll is ignored.
    ///
    /// # Errors
    /// [`ArenaError::BadLadder`] naming the marker when it has no usable `height` extra or its
    /// +Z is not level.
    pub fn from_marker(marker: &LevelMarker) -> Result<Self, ArenaError> {
        let bad = || ArenaError::BadLadder {
            marker: marker.name.clone(),
        };
        let height = number_extra(marker, "height").ok_or_else(bad)?;
        Self::new(marker.position, marker.rotation * Vec3::Z, height).map_err(|_| bad())
    }

    /// The floor point under the rungs.
    #[must_use]
    pub fn foot(&self) -> Vec3 {
        self.foot
    }

    /// The level direction the ladder faces, toward the climber.
    #[must_use]
    pub fn out(&self) -> Vec3 {
        self.out
    }

    /// The height of the platform the ladder reaches above its foot.
    #[must_use]
    pub fn height(&self) -> f32 {
        self.height
    }

    /// The height of the platform's surface.
    #[must_use]
    pub fn platform(&self) -> f32 {
        self.foot.y + self.height
    }

    /// The point on the climb line at height `y`.
    #[must_use]
    pub fn line_point(&self, y: f32, tuning: &LadderTuning) -> Vec3 {
        let level = self.foot + self.out * tuning.standoff;
        Vec3::new(level.x, y, level.z)
    }

    /// The point a climber steps to off the top, level with `y`.
    #[must_use]
    pub fn landing_point(&self, y: f32, tuning: &LadderTuning) -> Vec3 {
        let level = self.foot - self.out * tuning.landing;
        Vec3::new(level.x, y, level.z)
    }

    /// The point on the climb line, or on the way off the top, a climber at `feet` that wants to
    /// `want` heads for.
    ///
    /// Up to `top_rest` under the platform the climber is on the line: up and down run along
    /// it, and holding stays. Past that, going up runs along the line, then across to the
    /// landing once within 1 cm of the platform's height (a test against the platform only, so
    /// a target above the feet cannot send the climber back and forth over the edge); holding or
    /// going down first goes back over the line, level, then down to the highest rung or on down.
    #[must_use]
    pub fn heading(&self, feet: Vec3, want: Want, tuning: &LadderTuning) -> Vec3 {
        let platform = self.platform();
        let rest = platform - tuning.top_rest;
        let line = |y: f32| self.line_point(y, tuning);
        let off_the_line = flat_distance(feet, line(feet.y)) > ON_THE_LINE;
        let down = line(self.foot.y - BELOW_THE_FLOOR);
        if feet.y <= rest {
            return match want {
                Want::Up => line(platform + EDGE_CLEARANCE),
                Want::Hold if off_the_line => line(feet.y),
                Want::Hold => feet,
                Want::Down => down,
            };
        }
        match want {
            Want::Up if feet.y >= platform - ACROSS_WITHIN => self.landing_point(feet.y, tuning),
            Want::Up => line(platform + EDGE_CLEARANCE),
            _ if off_the_line => line(feet.y),
            Want::Hold => line(rest),
            Want::Down => down,
        }
    }

    /// Whether `feet_y` is in the ladder's upper half, where a climber began at the top.
    #[must_use]
    pub fn is_upper_half(&self, feet_y: f32) -> bool {
        feet_y > self.foot.y + self.height / 2.0
    }
}

#[cfg(test)]
#[path = "ladder_tests.rs"]
mod tests;

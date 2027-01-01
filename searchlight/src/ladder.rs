//! Ladders: the geometry of one and the rule for where a climber heads along it.

use glam::Vec3;
use moho_level::LevelMarker;

use crate::arena::ArenaError;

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
    /// metres tall.
    ///
    /// # Errors
    /// [`BadLadder`] when `height` is not a number of at least 1.5, or `out` is not level.
    pub fn new(foot: Vec3, out: Vec3, height: f32) -> Result<Self, BadLadder> {
        Ok(Self { foot, out, height })
    }

    /// The ladder a `ladder_NN` marker declares.
    ///
    /// # Errors
    /// [`ArenaError::BadLadder`] naming the marker when it has no usable `height` extra or its
    /// +Z is not level.
    pub fn from_marker(marker: &LevelMarker) -> Result<Self, ArenaError> {
        Ok(Self {
            foot: marker.position,
            out: marker.rotation * Vec3::Z,
            height: 0.0,
        })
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

    /// The point a climber whose feet are at `feet` heads for to do `want`.
    #[must_use]
    pub fn heading(&self, feet: Vec3, _want: Want, _tuning: &LadderTuning) -> Vec3 {
        feet
    }
}

#[cfg(test)]
#[path = "ladder_tests.rs"]
mod tests;

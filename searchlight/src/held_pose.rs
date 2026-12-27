//! Where the held rifle sits relative to the view, as data: a pose and an ease between poses.

/// How far the rifle is moved and turned from shouldered, in the view's frame (X to the view's
/// left, Y up, Z ahead), about the right hand's grip.
///
/// Metres: `down` is toward the floor, `back` toward the eye, `side` toward the view's left.
/// Radians: `pitch` turns the muzzle down, `yaw` turns it to the left, `roll` tips the rifle's top
/// toward the left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeldPose {
    pub down: f32,
    pub back: f32,
    pub side: f32,
    pub pitch: f32,
    pub yaw: f32,
    pub roll: f32,
}

impl HeldPose {
    /// The rifle shouldered: no offset and no turn.
    pub const SHOULDERED: Self = Self {
        down: 0.0,
        back: 0.0,
        side: 0.0,
        pitch: 0.0,
        yaw: 0.0,
        roll: 0.0,
    };
}

/// A move from one [`HeldPose`] to another over a number of sim ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldPoseEase {
    from: HeldPose,
    goal: HeldPose,
}

impl HeldPoseEase {
    /// An ease at rest on `pose`.
    #[must_use]
    pub fn new(pose: HeldPose) -> Self {
        Self {
            from: pose,
            goal: pose,
        }
    }

    /// Aims at `goal`, to be reached `ticks` calls of [`Self::step`] from now, starting from where
    /// the ease is now. `ticks` of zero is on `goal` at once. Aiming at the goal it already has
    /// changes nothing.
    pub fn aim(&mut self, _goal: HeldPose, _ticks: u32) {}

    /// Moves the ease on by one tick.
    pub fn step(&mut self) {}

    /// Where the ease is now.
    #[must_use]
    pub fn pose(&self) -> HeldPose {
        self.from
    }

    /// The pose the ease is heading for.
    #[must_use]
    pub fn goal(&self) -> HeldPose {
        self.goal
    }
}

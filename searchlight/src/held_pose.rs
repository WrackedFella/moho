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

    /// This pose moved `amount` of the way to `goal`: this at 0 and `goal` at 1.
    pub(crate) fn toward(self, goal: Self, amount: f32) -> Self {
        let mix = |from: f32, to: f32| from + (to - from) * amount;
        Self {
            down: mix(self.down, goal.down),
            back: mix(self.back, goal.back),
            side: mix(self.side, goal.side),
            pitch: mix(self.pitch, goal.pitch),
            yaw: mix(self.yaw, goal.yaw),
            roll: mix(self.roll, goal.roll),
        }
    }
}

/// A move from one [`HeldPose`] to another over a number of sim ticks, easing in and out.
///
/// A new goal starts from where the ease is, so a goal changed part way never makes the rifle
/// jump. It touches no rule: the sim reads it only to draw the rifle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldPoseEase {
    from: HeldPose,
    goal: HeldPose,
    now: HeldPose,
    raised_from: f32,
    raised_now: f32,
    goal_raised: f32,
    ticks: u32,
    done: u32,
}

/// The smoothstep curve at `t`, which is clamped to 0 to 1 first: 0 at 0, 1 at 1, flat at both.
pub(crate) fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far the rifle is raised in `pose`: 1 shouldered, 0 in every other pose.
fn raised_in(pose: HeldPose) -> f32 {
    if pose == HeldPose::SHOULDERED {
        1.0
    } else {
        0.0
    }
}

impl HeldPoseEase {
    /// An ease at rest on `pose`.
    #[must_use]
    pub fn new(pose: HeldPose) -> Self {
        Self {
            from: pose,
            goal: pose,
            now: pose,
            raised_from: raised_in(pose),
            raised_now: raised_in(pose),
            goal_raised: raised_in(pose),
            ticks: 0,
            done: 0,
        }
    }

    /// Aims at `goal`, to be reached `ticks` calls of [`Self::step`] from now, starting from where
    /// the ease is now. `ticks` of zero is on `goal` at once. Aiming at the goal it already has
    /// changes nothing, so the move under way keeps its length.
    pub fn aim(&mut self, goal: HeldPose, ticks: u32) {
        self.aim_with(goal, raised_in(goal), ticks);
    }

    fn aim_with(&mut self, goal: HeldPose, goal_raised: f32, ticks: u32) {
        if goal == self.goal {
            return;
        }
        self.from = self.now;
        self.raised_from = self.raised_now;
        self.goal = goal;
        self.goal_raised = goal_raised;
        self.ticks = ticks;
        self.done = 0;
        if ticks == 0 {
            self.now = goal;
            self.raised_now = goal_raised;
        }
    }

    /// [`Self::aim`] for a goal that counts as raised: how far the rifle is raised eases toward 1
    /// at `goal`, whatever its numbers, as it does toward [`HeldPose::SHOULDERED`].
    pub fn aim_raised(&mut self, goal: HeldPose, ticks: u32) {
        self.aim_with(goal, 1.0, ticks);
    }

    /// Moves the ease on by one tick; on its goal it stays. The last tick lands exactly on the goal.
    pub fn step(&mut self) {
        if self.done >= self.ticks {
            return;
        }
        self.done += 1;
        if self.done == self.ticks {
            self.now = self.goal;
            self.raised_now = self.goal_raised;
        } else {
            let t = self.done as f32 / self.ticks as f32;
            let eased = smoothstep(t);
            self.now = self.from.toward(self.goal, eased);
            self.raised_now = self.raised_from + (self.goal_raised - self.raised_from) * eased;
        }
    }

    /// Where the ease is now.
    #[must_use]
    pub fn pose(&self) -> HeldPose {
        self.now
    }

    /// How far the rifle is raised, from 0 to 1: eased over the same ticks and curve as the pose
    /// toward 1 for [`HeldPose::SHOULDERED`] and 0 for every other pose, whatever its numbers.
    #[must_use]
    pub fn raised(&self) -> f32 {
        self.raised_now
    }

    /// The pose the ease is heading for.
    #[must_use]
    pub fn goal(&self) -> HeldPose {
        self.goal
    }
}

//! How fast a mover goes by the direction it moves relative to where it faces.

/// The pace of a move on the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gait {
    /// Any move with a backward part.
    Walk,
    /// The default pace of a move with no backward part.
    Jog,
    /// A jog with sprint allowed and asked for.
    Sprint,
}

impl Gait {
    /// The gait of a move with `forward` and `right` input (forward positive, right positive)
    /// while `sprinting` and `walking`: a negative `forward`, or `walking`, is a [`Gait::Walk`]
    /// whatever else holds, so back-diagonals walk; otherwise `sprinting` makes it a
    /// [`Gait::Sprint`] and else a [`Gait::Jog`]. `right` does not change the gait. `sprinting`
    /// is the already-permitted sprint, not the raw key.
    #[must_use]
    pub fn of(forward: f32, _right: f32, sprinting: bool, walking: bool) -> Gait {
        if forward < 0.0 || walking {
            Gait::Walk
        } else if sprinting {
            Gait::Sprint
        } else {
            Gait::Jog
        }
    }
}

/// The speed of each gait, in m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GaitSpeeds {
    pub walk: f32,
    pub jog: f32,
    pub sprint: f32,
}

impl GaitSpeeds {
    /// The speed of `gait`.
    #[must_use]
    pub fn speed(self, gait: Gait) -> f32 {
        match gait {
            Gait::Walk => self.walk,
            Gait::Jog => self.jog,
            Gait::Sprint => self.sprint,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIGHTS: [f32; 7] = [-1.0, -0.5, -0.0, 0.0, 0.5, 1.0, 100.0];

    #[test]
    fn any_backward_part_walks() {
        for forward in [-1.0, -0.5, -1e-6, f32::MIN] {
            for right in RIGHTS {
                for sprinting in [false, true] {
                    assert_eq!(
                        Gait::of(forward, right, sprinting, false),
                        Gait::Walk,
                        "({forward}, {right}) sprinting {sprinting}"
                    );
                }
            }
        }
    }

    #[test]
    fn no_backward_part_jogs_or_sprints() {
        for (forward, right) in [
            (1.0, 0.0),
            (0.0, 1.0),
            (0.0, -1.0),
            (1.0, 1.0),
            (1.0, -1.0),
            (0.5, -0.5),
        ] {
            assert_eq!(
                Gait::of(forward, right, false, false),
                Gait::Jog,
                "({forward}, {right})"
            );
            assert_eq!(
                Gait::of(forward, right, true, false),
                Gait::Sprint,
                "({forward}, {right})"
            );
        }
    }

    #[test]
    fn zero_forward_is_not_backward() {
        for forward in [0.0, -0.0] {
            assert_eq!(Gait::of(forward, 1.0, false, false), Gait::Jog);
            assert_eq!(Gait::of(forward, -1.0, true, false), Gait::Sprint);
        }
    }

    #[test]
    fn walking_walks_whatever_the_direction_or_sprint() {
        for forward in [-1.0, -0.0, 0.0, 0.5, 1.0] {
            for right in RIGHTS {
                for sprinting in [false, true] {
                    assert_eq!(
                        Gait::of(forward, right, sprinting, true),
                        Gait::Walk,
                        "({forward}, {right}) sprinting {sprinting}"
                    );
                }
            }
        }
        assert_eq!(Gait::of(1.0, 0.0, false, false), Gait::Jog);
        assert_eq!(Gait::of(1.0, 0.0, true, false), Gait::Sprint);
        assert_eq!(Gait::of(-1.0, 0.0, true, false), Gait::Walk);
    }

    #[test]
    fn speed_reads_each_field() {
        let speeds = GaitSpeeds {
            walk: 1.9,
            jog: 6.0,
            sprint: 7.5,
        };

        assert_eq!(speeds.speed(Gait::Walk), 1.9);
        assert_eq!(speeds.speed(Gait::Jog), 6.0);
        assert_eq!(speeds.speed(Gait::Sprint), 7.5);
    }
}

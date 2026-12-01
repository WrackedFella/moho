//! How fast a mover goes by the direction it moves relative to where it faces.

/// The pace of a move on the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gait {
    Walk,
    Jog,
    Sprint,
}

impl Gait {
    /// The gait of a move with `forward` and `right` input while `sprinting`.
    pub fn of(forward: f32, right: f32, sprinting: bool) -> Gait {
        let _ = (forward, right, sprinting);
        Gait::Jog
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
    pub fn speed(self, gait: Gait) -> f32 {
        let _ = gait;
        0.0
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
                        Gait::of(forward, right, sprinting),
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
                Gait::of(forward, right, false),
                Gait::Jog,
                "({forward}, {right})"
            );
            assert_eq!(
                Gait::of(forward, right, true),
                Gait::Sprint,
                "({forward}, {right})"
            );
        }
    }

    #[test]
    fn zero_forward_is_not_backward() {
        for forward in [0.0, -0.0] {
            assert_eq!(Gait::of(forward, 1.0, false), Gait::Jog);
            assert_eq!(Gait::of(forward, -1.0, true), Gait::Sprint);
        }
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

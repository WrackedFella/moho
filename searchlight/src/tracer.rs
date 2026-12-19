//! Where a round's streak is drawn so it leaves the barrel's end the player sees: a pure
//! function of numbers, with no renderer and no sim types.

use glam::Vec3;

/// How far a round flies, in metres, before the streak's head is exactly the round's path.
const JOIN_LENGTH: f32 = 6.0;

/// A round's join from the drawn muzzle to its path, fixed on the first frame the round is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// The round's first-seen trace `from`.
    pub launch: Vec3,
    /// The drawn muzzle on the round's first frame, less `launch`.
    pub gap: Vec3,
}

/// Where the streak's head goes this frame, or `None` to draw no streak.
///
/// `path` is where the round is, `heading` its direction, `muzzle` this frame's drawn muzzle,
/// `ended` whether the round has stopped and `length` the streak's length.
///
/// The gap between the round's launch point and the drawn muzzle fades out over
/// [`JOIN_LENGTH`] metres of flight, so beyond it the head is exactly `path`. While the head
/// would be less than `length` ahead of `muzzle` along `heading`, it is held at `length` ahead,
/// so the streak's back end sits on the muzzle and never behind it; a round that has `ended`
/// in that state draws nothing. On the round's first drawn frame every point of the streak is
/// within the gap's length of the round's path line; later frames add however far the drawn
/// muzzle has moved since.
pub fn streak_head(
    join: &Join,
    path: Vec3,
    heading: Vec3,
    muzzle: Vec3,
    ended: bool,
    length: f32,
) -> Option<Vec3> {
    let heading = heading.normalize_or_zero();
    let flown = (path - join.launch).dot(heading);
    let faded = 1.0 - (flown / JOIN_LENGTH).clamp(0.0, 1.0);
    let head = path + join.gap * faded;
    if (head - muzzle).dot(heading) >= length {
        return Some(head);
    }
    if ended {
        return None;
    }
    Some(muzzle + heading * length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const STREAK: f32 = 3.0;

    fn unit(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x, y, z).normalize()
    }

    fn join(launch: Vec3, gap: Vec3) -> Join {
        Join { launch, gap }
    }

    /// The streak's back end for a head: `length` behind it along `heading`.
    fn back_end(head: Vec3, heading: Vec3) -> Vec3 {
        head - heading * STREAK
    }

    fn direction() -> impl Strategy<Value = Vec3> {
        (-1.0_f32..=1.0, -1.0_f32..=1.0, -1.0_f32..=1.0)
            .prop_filter("a direction needs some length", |(x, y, z)| {
                Vec3::new(*x, *y, *z).length() > 0.1
            })
            .prop_map(|(x, y, z)| unit(x, y, z))
    }

    /// A gap of at most 0.2 m in any direction.
    fn gap() -> impl Strategy<Value = Vec3> {
        (-0.115_f32..=0.115, -0.115_f32..=0.115, -0.115_f32..=0.115)
            .prop_map(|(x, y, z)| Vec3::new(x, y, z))
    }

    fn launch() -> impl Strategy<Value = Vec3> {
        (-50.0_f32..=50.0, 0.0_f32..=10.0, -50.0_f32..=50.0)
            .prop_map(|(x, y, z)| Vec3::new(x, y, z))
    }

    proptest! {
        #[test]
        fn the_back_end_is_never_behind_the_muzzle(
            launch in launch(),
            heading in direction(),
            gap in gap(),
            distance in 0.0_f32..=50.0,
            ended in any::<bool>(),
        ) {
            let muzzle = launch + gap;
            let path = launch + heading * distance;

            let head = streak_head(&join(launch, gap), path, heading, muzzle, ended, STREAK);

            if let Some(head) = head {
                let behind = (back_end(head, heading) - muzzle).dot(heading);
                prop_assert!(
                    behind >= -1e-3,
                    "the back end is {behind} m behind the muzzle (head {head}, muzzle {muzzle})"
                );
            }
        }

        #[test]
        fn every_point_of_the_streak_is_within_the_gap_of_the_path(
            launch in launch(),
            heading in direction(),
            gap in gap(),
            distance in 0.0_f32..=50.0,
            along in 0.0_f32..=1.0,
        ) {
            let muzzle = launch + gap;
            let path = launch + heading * distance;

            let head = streak_head(&join(launch, gap), path, heading, muzzle, false, STREAK);

            let head = head.expect("a round in flight draws a streak");
            let point = head - heading * (STREAK * along);
            let off = point - path;
            let lateral = off - heading * off.dot(heading);
            prop_assert!(
                lateral.length() <= gap.length() + 1e-3,
                "the streak is {} m off the path, the gap is {}",
                lateral.length(),
                gap.length()
            );
        }
    }

    #[test]
    fn beyond_the_join_length_the_head_is_the_rounds_path() {
        let launch = Vec3::new(1.0, 1.5, -2.0);
        let gap = Vec3::new(0.08, -0.05, 0.02);
        let muzzle = launch + gap;
        for heading in [Vec3::Z, unit(0.3, 0.1, 0.9), unit(-1.0, 0.2, -0.4)] {
            for distance in [7.0, 20.0, 50.0] {
                let path = launch + heading * distance;

                let head = streak_head(&join(launch, gap), path, heading, muzzle, false, STREAK);

                assert_eq!(head, Some(path), "heading {heading}, distance {distance}");
            }
        }
    }

    #[test]
    fn the_head_fades_the_gap_out_linearly_over_the_join_length() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let gap = Vec3::new(0.1, 0.0, 0.0);
        let muzzle = launch + gap;
        let path = launch + Vec3::Z * 4.5;

        let head = streak_head(&join(launch, gap), path, Vec3::Z, muzzle, false, STREAK)
            .expect("a round in flight draws a streak");

        let expected = path + gap * (1.0 - 4.5 / JOIN_LENGTH);
        assert!(
            head.distance(expected) < 1e-4,
            "head {head}, expected {expected}"
        );
    }

    #[test]
    fn a_fresh_round_has_its_back_end_on_the_drawn_muzzle() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let gap = Vec3::new(0.1, -0.03, -0.05);
        let muzzle = launch + gap;
        let heading = unit(0.1, 0.05, 1.0);

        let head = streak_head(&join(launch, gap), launch, heading, muzzle, false, STREAK)
            .expect("a round in flight draws a streak");

        let back = back_end(head, heading);
        assert!(
            back.distance(muzzle) < 1e-4,
            "back end {back}, muzzle {muzzle}"
        );
    }

    #[test]
    fn a_round_in_flight_near_its_start_is_pinned_not_hidden() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let gap = Vec3::new(0.05, 0.0, 0.0);
        let muzzle = launch + gap;
        let path = launch + Vec3::Z * 1.0;

        let head = streak_head(&join(launch, gap), path, Vec3::Z, muzzle, false, STREAK)
            .expect("a round in flight draws a streak");

        let expected = muzzle + Vec3::Z * STREAK;
        assert!(
            head.distance(expected) < 1e-4,
            "head {head}, expected {expected}"
        );
    }

    #[test]
    fn a_round_that_stops_within_a_streak_of_the_muzzle_draws_nothing() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let gap = Vec3::new(0.05, 0.0, 0.0);
        let muzzle = launch + gap;
        for distance in [0.0, 1.0, 2.5] {
            let path = launch + Vec3::Z * distance;

            let head = streak_head(&join(launch, gap), path, Vec3::Z, muzzle, true, STREAK);

            assert_eq!(head, None, "stopped {distance} m from the muzzle");
        }
    }

    #[test]
    fn a_round_that_stops_beyond_a_streak_of_the_muzzle_keeps_its_streak() {
        let launch = Vec3::new(0.0, 1.5, 0.0);
        let gap = Vec3::new(0.05, 0.0, 0.0);
        let muzzle = launch + gap;
        let path = launch + Vec3::Z * 10.0;

        let head = streak_head(&join(launch, gap), path, Vec3::Z, muzzle, true, STREAK);

        assert_eq!(head, Some(path));
    }
}

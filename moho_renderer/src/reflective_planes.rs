//! Renderer-side store of reflective planes keyed by [`ReflectivePlaneId`].

use moho_render_api::{ReflectivePlane, ReflectivePlaneId};
use std::collections::BTreeMap;
use std::time::Duration;

/// Seconds after which the ripple clock wraps to zero.
pub(crate) const RIPPLE_PERIOD: f32 = 256.0;

/// The reflective planes a game has declared, drawn each frame until removed.
///
/// Kept in id order so the order planes reach the backend is deterministic.
#[derive(Debug, Default)]
pub struct ReflectivePlanes {
    live: BTreeMap<ReflectivePlaneId, ReflectivePlane>,
    clock: Duration,
}

impl ReflectivePlanes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Move the ripple clock on by `dt`; a game that declares water calls it once per frame.
    pub fn advance(&mut self, dt: Duration) {
        let period = Duration::from_secs_f32(RIPPLE_PERIOD).as_nanos();
        // Both terms are under u128's range after the reduction, so the sum cannot overflow.
        let wrapped = (self.clock.as_nanos() % period + dt.as_nanos() % period) % period;
        self.clock = Duration::from_nanos(
            u64::try_from(wrapped).expect("a wrapped clock is under 256 s, which fits in u64 ns"),
        );
    }

    /// The ripple clock in seconds, wrapped to `0..`[`RIPPLE_PERIOD`].
    #[must_use]
    pub(crate) fn ripple_clock(&self) -> f32 {
        let seconds = self.clock.as_secs_f32();
        // A clock a hair under the period rounds up to it in f32; that is the wrap point.
        if seconds >= RIPPLE_PERIOD {
            0.0
        } else {
            seconds
        }
    }

    /// Add or replace the plane under `id`.
    pub fn upsert(&mut self, id: ReflectivePlaneId, plane: ReflectivePlane) {
        self.live.insert(id, plane);
    }

    /// Remove the plane under `id`; an unknown id is a no-op.
    pub fn remove(&mut self, id: ReflectivePlaneId) {
        self.live.remove(&id);
    }

    pub fn clear(&mut self) {
        self.live.clear();
    }

    /// The declared planes in id order.
    pub fn planes(&self) -> Vec<ReflectivePlane> {
        self.live.values().copied().collect()
    }

    /// Replace the contents of `out` with the declared planes in id order, reusing its
    /// allocation.
    pub(crate) fn copy_into(&self, out: &mut Vec<ReflectivePlane>) {
        out.clear();
        out.extend(self.live.values().copied());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use moho_render_api::ReflectiveKind;

    fn plane_at(x: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(x, 0.0, 0.0),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane")
    }

    fn xs(planes: &ReflectivePlanes) -> Vec<f32> {
        planes.planes().iter().map(|p| p.origin().x).collect()
    }

    #[test]
    fn upsert_replaces_and_remove_drops() {
        let mut planes = ReflectivePlanes::new();
        planes.upsert(ReflectivePlaneId(9), plane_at(9.0));
        planes.upsert(ReflectivePlaneId(2), plane_at(2.0));
        planes.upsert(ReflectivePlaneId(5), plane_at(5.0));

        assert_eq!(
            xs(&planes),
            vec![2.0, 5.0, 9.0],
            "id order, not insert order"
        );

        planes.upsert(ReflectivePlaneId(5), plane_at(50.0));

        assert_eq!(xs(&planes), vec![2.0, 50.0, 9.0], "replaced in place");

        planes.remove(ReflectivePlaneId(2));
        planes.remove(ReflectivePlaneId(404));

        assert_eq!(xs(&planes), vec![50.0, 9.0], "dropped, unknown id ignored");

        planes.clear();

        assert!(planes.planes().is_empty());
    }

    #[test]
    fn advance_accumulates_frame_time() {
        let mut planes = ReflectivePlanes::new();
        let start = planes.ripple_clock();

        planes.advance(Duration::from_millis(16));
        planes.advance(Duration::from_millis(16));
        planes.advance(Duration::from_millis(16));
        planes.advance(Duration::ZERO);

        assert_eq!(start, 0.0, "a new store starts at zero");
        assert!(
            (planes.ripple_clock() - 0.048).abs() < 1e-6,
            "{}",
            planes.ripple_clock()
        );
    }

    #[test]
    fn clock_wraps_at_the_ripple_period() {
        let mut planes = ReflectivePlanes::new();

        planes.advance(Duration::from_secs_f32(RIPPLE_PERIOD - 1.0));
        let before = planes.ripple_clock();
        planes.advance(Duration::from_secs(3));
        let after = planes.ripple_clock();

        assert_eq!(RIPPLE_PERIOD, 256.0);
        assert!((before - 255.0).abs() < 1e-3, "{before}");
        assert!((after - 2.0).abs() < 1e-3, "{after}");
    }

    #[test]
    fn a_huge_frame_time_does_not_overflow_the_clock() {
        let mut planes = ReflectivePlanes::new();
        planes.advance(Duration::from_secs(5));

        planes.advance(Duration::MAX);
        let after_max = planes.ripple_clock();
        let mut fresh = ReflectivePlanes::new();
        fresh.advance(Duration::from_secs(256 * 1000 + 3));

        assert!((0.0..RIPPLE_PERIOD).contains(&after_max), "{after_max}");
        assert_eq!(fresh.ripple_clock(), 3.0);
    }

    #[test]
    fn the_clock_never_reads_as_the_period() {
        let mut planes = ReflectivePlanes::new();

        planes.advance(Duration::from_secs_f64(255.999_999_9));

        let clock = planes.ripple_clock();
        assert!(
            (0.0..RIPPLE_PERIOD).contains(&clock),
            "a clock just under the period reads {clock}"
        );
    }

    #[test]
    fn clock_is_exactly_zero_at_a_whole_period_and_stays_precise_after_many() {
        let mut planes = ReflectivePlanes::new();

        planes.advance(Duration::from_secs(256));
        let at_period = planes.ripple_clock();
        for _ in 0..1000 {
            planes.advance(Duration::from_secs(256));
        }
        planes.advance(Duration::from_millis(1500));

        assert_eq!(at_period, 0.0);
        assert!(
            (planes.ripple_clock() - 1.5).abs() < 1e-4,
            "a thousand wraps later the clock still reads 1.5 s, got {}",
            planes.ripple_clock()
        );
    }
}

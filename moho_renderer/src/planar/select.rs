//! Which reflective planes get a planar pass this frame.

use super::MirrorQuality;
use glam::{Mat4, Vec3, Vec4};
use moho_render_api::ReflectivePlane;

/// The most planar passes a frame draws.
pub(crate) const MAX_PLANAR_PASSES: usize = 2;

/// Indices into `planes` of the mirrors and water to draw a planar pass for, nearest `origin`
/// to `eye` first, at most [`MAX_PLANAR_PASSES`] between them.
///
/// A plane qualifies when the camera is in front of it (`dot(normal, eye - origin) > 0`)
/// and its rectangle is not wholly outside the frustum `view_proj` describes (all four
/// corners outside one frustum side). Quality Off selects none.
pub(crate) fn select_planes(
    planes: &[ReflectivePlane],
    eye: Vec3,
    view_proj: Mat4,
    quality: MirrorQuality,
) -> Vec<usize> {
    if quality == MirrorQuality::Off {
        return Vec::new();
    }
    nearest_visible(planes, eye, view_proj, |_| true)
}

/// Like [`select_planes`] at any quality, for the planes `keep` accepts only.
pub(crate) fn nearest_visible(
    planes: &[ReflectivePlane],
    eye: Vec3,
    view_proj: Mat4,
    keep: impl Fn(&ReflectivePlane) -> bool,
) -> Vec<usize> {
    let mut candidates: Vec<(f32, usize)> = visible_planes(planes, eye, view_proj)
        .filter(|(_, plane)| keep(plane))
        .map(|(index, plane)| (plane.origin().distance_squared(eye), index))
        .collect();
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    candidates
        .into_iter()
        .take(MAX_PLANAR_PASSES)
        .map(|(_, index)| index)
        .collect()
}

/// The planes, with their indices, the camera is in front of and whose rectangle is not
/// wholly outside the frustum, in `planes` order.
pub(crate) fn visible_planes(
    planes: &[ReflectivePlane],
    eye: Vec3,
    view_proj: Mat4,
) -> impl Iterator<Item = (usize, &ReflectivePlane)> {
    planes
        .iter()
        .enumerate()
        .filter(move |(_, plane)| plane.normal().dot(eye - plane.origin()) > 0.0)
        .filter(move |(_, plane)| !outside_frustum(&plane.corners(), view_proj))
}

/// Whether every one of `corners` is outside the same side of the reversed-Z frustum
/// `view_proj` describes: left, right, bottom, top, near (`z > w`, which a point behind the
/// camera also fails) or far (`z < 0`).
fn outside_frustum(corners: &[Vec3; 4], view_proj: Mat4) -> bool {
    let clip = corners.map(|c| view_proj * c.extend(1.0));
    let sides: [fn(Vec4) -> bool; 6] = [
        |c| c.x < -c.w,
        |c| c.x > c.w,
        |c| c.y < -c.w,
        |c| c.y > c.w,
        |c| c.z > c.w,
        |c| c.z < 0.0,
    ];
    sides.iter().any(|outside| clip.iter().all(|c| outside(*c)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::camera::rh::view::look_at_mat4;
    use moho_render_api::{Lens, ReflectiveKind, WaterLook};

    const EYE: Vec3 = Vec3::new(0.0, 1.7, 0.0);

    fn view_proj() -> Mat4 {
        let lens = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        };
        lens.projection(16.0 / 9.0) * look_at_mat4(EYE, EYE + Vec3::NEG_Z, Vec3::Y)
    }

    /// A wall mirror `distance` metres ahead of the camera (on its -z side) and `x` to the
    /// right, facing `normal` (+z faces the camera).
    fn wall(x: f32, distance: f32, normal: Vec3, half_extents: [f32; 2]) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(x, 1.7, -distance),
            normal,
            Vec3::Y,
            half_extents,
        )
        .expect("a valid test plane")
    }

    fn facing_camera(x: f32, distance: f32) -> ReflectivePlane {
        wall(x, distance, Vec3::Z, [1.0, 1.0])
    }

    fn facing_camera_at(origin: Vec3) -> ReflectivePlane {
        ReflectivePlane::new(ReflectiveKind::Mirror, origin, Vec3::Z, Vec3::Y, [1.0, 1.0])
            .expect("a valid test plane")
    }

    fn select(planes: &[ReflectivePlane], quality: MirrorQuality) -> Vec<usize> {
        select_planes(planes, EYE, view_proj(), quality)
    }

    #[test]
    fn a_plane_facing_away_is_skipped() {
        let planes = [
            wall(0.0, 10.0, Vec3::NEG_Z, [1.0, 1.0]),
            facing_camera(0.0, 12.0),
        ];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![1], "only the plane facing the camera");
    }

    #[test]
    fn a_plane_edge_on_to_the_camera_is_skipped() {
        let sideways = ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(0.0, 1.7, -10.0),
            Vec3::X,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane");
        let planes = [sideways, facing_camera(0.0, 12.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(
            selected,
            vec![1],
            "the camera is level with the first plane's side"
        );
    }

    #[test]
    fn a_plane_outside_the_frustum_is_skipped() {
        let planes = [
            facing_camera(500.0, 10.0),
            facing_camera(0.0, 10.0),
            wall(0.0, -10.0, Vec3::NEG_Z, [1.0, 1.0]),
            facing_camera_at(Vec3::new(0.0, 300.0, -10.0)),
        ];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(
            selected,
            vec![1],
            "off to the side, behind the camera and far overhead are all skipped"
        );
    }

    #[test]
    fn a_plane_straddling_the_frustum_edge_is_selected() {
        // The view is about 13.6 m half-wide at 10 m; the plane runs 12.6 to 14.6 m.
        let planes = [facing_camera(13.6, 10.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(
            selected,
            vec![0],
            "its left corners are inside, its right ones outside"
        );
    }

    #[test]
    fn a_plane_larger_than_the_view_is_selected() {
        let planes = [wall(0.0, 10.0, Vec3::Z, [200.0, 200.0])];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(
            selected,
            vec![0],
            "every corner is outside, yet the plane fills the view"
        );
    }

    #[test]
    fn nearest_planes_win_past_the_cap() {
        let planes = [
            facing_camera(0.0, 40.0),
            facing_camera(0.0, 10.0),
            facing_camera(0.0, 30.0),
            facing_camera(0.0, 20.0),
        ];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(MAX_PLANAR_PASSES, 2);
        assert_eq!(selected, vec![1, 3], "the 10 m plane, then the 20 m one");
    }

    #[test]
    fn fewer_planes_than_the_cap_are_all_selected_nearest_first() {
        let planes = [facing_camera(0.0, 25.0), facing_camera(0.0, 5.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![1, 0]);
    }

    #[test]
    fn a_plane_facing_the_camera_but_wholly_behind_it_is_skipped() {
        let behind = wall(0.0, -10.0, Vec3::NEG_Z, [1.0, 1.0]);
        assert!(
            behind.normal().dot(EYE - behind.origin()) > 0.0,
            "the plane's normal faces the eye"
        );
        let planes = [behind, facing_camera(0.0, 10.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![1], "the plane behind the eye is not drawn");
    }

    #[test]
    fn planes_at_the_same_distance_are_selected_in_input_order() {
        let planes = [facing_camera(0.0, 10.0), facing_camera(0.0, 10.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![0, 1]);
    }

    #[test]
    fn a_tie_for_the_last_slot_goes_to_the_lower_input_index() {
        let planes = [
            facing_camera(0.0, 10.0),
            facing_camera(0.0, 10.0),
            facing_camera(0.0, 5.0),
        ];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![2, 0], "nearest, then the earlier of the tie");
    }

    #[test]
    fn a_huge_plane_with_corners_outside_different_sides_is_selected() {
        let wide = wall(0.0, 10.0, Vec3::Z, [1000.0, 1.0]);
        let huge = wall(0.0, 10.0, Vec3::Z, [1000.0, 1000.0]);

        let wide_selected = select(&[wide], MirrorQuality::Full);
        let huge_selected = select(&[huge], MirrorQuality::Full);

        assert_eq!(
            wide_selected,
            vec![0],
            "corners left and right of the view, the rectangle crosses it"
        );
        assert_eq!(huge_selected, vec![0]);
    }

    #[test]
    fn quality_off_selects_nothing() {
        let planes = [facing_camera(0.0, 10.0), facing_camera(0.0, 20.0)];

        let full = select(&planes, MirrorQuality::Full);
        let half = select(&planes, MirrorQuality::Half);
        let off = select(&planes, MirrorQuality::Off);

        assert_eq!(full, vec![0, 1]);
        assert_eq!(half, vec![0, 1]);
        assert!(off.is_empty(), "{off:?}");
    }

    /// A water plane `distance` metres ahead of the camera, facing it like a wall.
    fn water_wall(distance: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Water(WaterLook::default()),
            Vec3::new(0.0, 1.7, -distance),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane")
    }

    /// A pool-like water plane lying flat at height `y`, `distance` metres ahead.
    fn pool(y: f32, distance: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Water(WaterLook::default()),
            Vec3::new(0.0, y, -distance),
            Vec3::Y,
            Vec3::NEG_Z,
            [3.0, 2.0],
        )
        .expect("a valid test plane")
    }

    #[test]
    fn a_visible_water_plane_is_selected() {
        let planes = [water_wall(10.0)];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(selected, vec![0], "water gets a planar pass like a mirror");
    }

    #[test]
    fn water_below_the_eye_is_selected_and_water_above_it_is_not() {
        let planes = [pool(3.0, 8.0), pool(0.9, 8.0)];

        let selected = select(&planes, MirrorQuality::Half);

        assert_eq!(
            selected,
            vec![1],
            "the surface above the eye faces away from it"
        );
    }

    #[test]
    fn a_water_plane_facing_away_or_outside_the_view_is_not_selected() {
        let away = ReflectivePlane::new(
            ReflectiveKind::Water(WaterLook::default()),
            Vec3::new(0.0, 1.7, -10.0),
            Vec3::NEG_Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane");
        let off_to_the_side = ReflectivePlane::new(
            ReflectiveKind::Water(WaterLook::default()),
            Vec3::new(500.0, 1.7, -10.0),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane");

        let selected = select(&[away, off_to_the_side], MirrorQuality::Full);

        assert!(selected.is_empty(), "{selected:?}");
    }

    #[test]
    fn mirrors_and_water_share_the_cap_nearest_first() {
        let planes = [
            facing_camera(0.0, 30.0),
            water_wall(10.0),
            facing_camera(0.0, 20.0),
            water_wall(40.0),
        ];

        let selected = select(&planes, MirrorQuality::Full);

        assert_eq!(MAX_PLANAR_PASSES, 2);
        assert_eq!(
            selected,
            vec![1, 2],
            "the 10 m water, then the 20 m mirror; the cap is shared"
        );
    }

    #[test]
    fn quality_off_selects_no_water() {
        let planes = [water_wall(10.0), facing_camera(0.0, 12.0), pool(0.9, 8.0)];

        let full = select(&planes, MirrorQuality::Full);
        let off = select(&planes, MirrorQuality::Off);

        assert_eq!(full.len(), 2, "{full:?}");
        assert!(off.is_empty(), "{off:?}");
    }
}

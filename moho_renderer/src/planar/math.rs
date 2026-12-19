//! The pure maths of a planar reflection: the mirrored camera and its oblique projection.

use glam::{Mat3, Mat4, Vec3, Vec4};
use moho_render_api::ReflectivePlane;

/// The Householder reflection across `plane`: it fixes the plane's points and swaps the
/// two sides. It flips winding, so what is drawn through it needs front faces clockwise.
pub(crate) fn reflection(plane: &ReflectivePlane) -> Mat4 {
    let n = plane.normal;
    let linear = Mat3::from_cols(
        Vec3::X - n * (2.0 * n.x),
        Vec3::Y - n * (2.0 * n.y),
        Vec3::Z - n * (2.0 * n.z),
    );
    let translation = n * (2.0 * n.dot(plane.origin));
    Mat4::from_mat3_translation(linear, translation)
}

/// `view` as seen by a camera mirrored in `plane`: `view * reflection(plane)`.
pub(crate) fn mirrored_view(view: Mat4, plane: &ReflectivePlane) -> Mat4 {
    view * reflection(plane)
}

/// `plane` as `(normal, d)` in the view space of `mirrored`, the view
/// [`mirrored_view`] gives for it: the clip plane [`oblique_projection`] takes, with the
/// mirrored camera (behind the plane) on its negative side.
pub(crate) fn clip_plane_in_view(mirrored: Mat4, plane: &ReflectivePlane) -> Vec4 {
    let world = plane.normal.extend(-plane.normal.dot(plane.origin));
    mirrored.inverse().transpose() * world
}

/// `proj`, an infinite reversed-Z projection, with its near plane replaced by `clip_plane`
/// (Lengyel's oblique near-plane clipping, for depth 1 at the near plane and 0 at infinity).
///
/// `clip_plane` is `(normal, d)` in the mirrored camera's view space, with `normal` pointing
/// away from the camera so the camera (the origin) has `d < 0`. Points on the plane map to
/// depth 1 and everything on the camera's side of it is clipped.
pub(crate) fn oblique_projection(proj: Mat4, clip_plane: Vec4) -> Mat4 {
    let far_corner =
        proj.inverse() * Vec4::new(clip_plane.x.signum(), clip_plane.y.signum(), 0.0, 1.0);
    let w_row = proj.row(3);
    let scale = w_row.dot(far_corner) / clip_plane.dot(far_corner);
    let mut rows = proj.transpose();
    rows.z_axis = w_row - clip_plane * scale;
    rows.transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use glam::camera::rh::view::look_at_mat4;
    use moho_render_api::{Lens, ReflectiveKind};
    use proptest::prelude::*;

    const TOLERANCE: f32 = 1e-3;

    fn plane(origin: Vec3, normal: Vec3) -> ReflectivePlane {
        ReflectivePlane {
            kind: ReflectiveKind::Mirror,
            origin,
            normal,
            up: normal.any_orthonormal_vector(),
            half_extents: [1.0, 1.0],
        }
    }

    fn direction(polar: f32, azimuth: f32) -> Vec3 {
        Vec3::new(
            polar.sin() * azimuth.cos(),
            polar.cos(),
            polar.sin() * azimuth.sin(),
        )
    }

    proptest! {
        #[test]
        fn reflection_fixes_plane_points_and_flips_the_normal_side(
            polar in 0.1f32..3.0,
            azimuth in 0.0f32..std::f32::consts::TAU,
            origin in (-20.0f32..20.0, -20.0f32..20.0, -20.0f32..20.0),
            along_right in -10.0f32..10.0,
            along_up in -10.0f32..10.0,
            off_plane in -10.0f32..10.0,
        ) {
            let normal = direction(polar, azimuth);
            let origin = Vec3::new(origin.0, origin.1, origin.2);
            let plane = plane(origin, normal);
            let reflect = reflection(&plane);
            let right = plane.up.cross(normal);
            let on_plane = origin + right * along_right + plane.up * along_up;
            let off = on_plane + normal * off_plane;

            let fixed = reflect.transform_point3(on_plane);
            let flipped = reflect.transform_point3(off);
            let back = reflect.transform_point3(flipped);

            prop_assert!(fixed.distance(on_plane) < TOLERANCE, "{fixed:?} vs {on_plane:?}");
            prop_assert!(
                flipped.distance(on_plane - normal * off_plane) < TOLERANCE,
                "{flipped:?} is not the mirror image of {off:?}"
            );
            prop_assert!(back.distance(off) < TOLERANCE, "reflecting twice is the identity");
            prop_assert!(
                reflect.transform_vector3(normal).distance(-normal) < TOLERANCE,
                "the normal flips"
            );
            prop_assert!((reflect.determinant() + 1.0).abs() < TOLERANCE, "a reflection flips handedness");
        }
    }

    #[test]
    fn mirrored_view_sees_the_scene_from_behind_the_plane() {
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let origin = Vec3::new(0.0, 1.0, -10.0);
        let normal = Vec3::new(0.2, 0.0, 1.0).normalize();
        let view = look_at_mat4(eye, origin, Vec3::Y);
        let plane = plane(origin, normal);
        let mirror_image = |p: Vec3| p - normal * (2.0 * normal.dot(p - origin));

        let mirrored = mirrored_view(view, &plane);

        let mirrored_eye = mirrored.inverse().transform_point3(Vec3::ZERO);
        assert!(
            mirrored_eye.distance(mirror_image(eye)) < TOLERANCE,
            "{mirrored_eye:?} is not the eye reflected in the plane"
        );
        assert!(normal.dot(mirrored_eye - origin) < 0.0, "behind the plane");
        assert!(
            normal.dot(eye - origin) > 0.0,
            "the real camera is in front"
        );
        assert!(
            mirrored.transform_point3(origin).z < 0.0,
            "the mirrored camera looks at the mirror"
        );
        assert!(
            mirrored.determinant() < 0.0,
            "the mirrored view flips winding"
        );
        let prop_between = Vec3::new(0.5, 1.0, -4.0);
        let room_behind_player = Vec3::new(-2.0, 1.5, 8.0);
        for (what, point) in [("prop", prop_between), ("room", room_behind_player)] {
            let seen = mirrored.transform_point3(point);
            let expected = view.transform_point3(mirror_image(point));
            assert!(
                seen.distance(expected) < TOLERANCE,
                "{what}: {seen:?} vs {expected:?}"
            );
        }
        let on_plane = origin + Vec3::new(0.0, 3.0, 0.0);
        assert!(
            mirrored
                .transform_point3(on_plane)
                .distance(view.transform_point3(on_plane))
                < TOLERANCE,
            "a point on the plane is seen where the real camera sees it"
        );
    }

    fn projection() -> Mat4 {
        Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        }
        .projection(16.0 / 9.0)
    }

    fn clip_plane_through(point: Vec3, normal_away_from_camera: Vec3) -> Vec4 {
        normal_away_from_camera.extend(-normal_away_from_camera.dot(point))
    }

    #[test]
    fn oblique_projection_maps_the_plane_to_depth_one_and_q_to_zero() {
        let proj = projection();
        let through = Vec3::new(0.5, -0.2, -6.0);
        let normal = Vec3::new(0.1, 0.2, -0.97).normalize();
        let plane = clip_plane_through(through, normal);
        let across = normal.any_orthonormal_vector();
        let along = normal.cross(across);

        let oblique = oblique_projection(proj, plane);

        for (a, b) in [(0.0, 0.0), (1.0, 0.5), (-0.8, 0.3), (0.4, -1.0)] {
            let on_plane = through + across * a + along * b;
            let clip = oblique * on_plane.extend(1.0);
            assert!(
                (clip.z / clip.w - 1.0).abs() < TOLERANCE,
                "{on_plane:?} has depth {}",
                clip.z / clip.w
            );
        }
        let far_corner = proj.inverse() * Vec4::new(plane.x.signum(), plane.y.signum(), 0.0, 1.0);
        let far = oblique * far_corner;
        assert!(
            far.w.abs() > TOLERANCE,
            "the far corner is a finite direction"
        );
        assert!(
            (far.z / far.w).abs() < TOLERANCE,
            "Q has depth {}",
            far.z / far.w
        );
        for row in [0, 1, 3] {
            assert!(
                oblique.row(row).abs_diff_eq(proj.row(row), 1e-6),
                "row {row} is not the near plane's, so it is unchanged"
            );
        }
        assert!(
            !oblique.row(2).abs_diff_eq(proj.row(2), 1e-3),
            "the depth row changes"
        );
    }

    #[test]
    fn oblique_projection_for_an_obliquely_seen_mirror_pins_the_plane_and_clips_behind_it() {
        let eye = Vec3::new(0.0, 1.7, 0.0);
        let (yaw, pitch) = (60.0_f32.to_radians(), 20.0_f32.to_radians());
        let dir = Vec3::new(
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            -yaw.cos() * pitch.cos(),
        );
        let hit = eye + dir * (8.0 / -dir.z);
        let wall = ReflectivePlane {
            kind: ReflectiveKind::Mirror,
            origin: hit,
            normal: Vec3::Z,
            up: Vec3::Y,
            half_extents: [5.0, 5.0],
        };
        let view = look_at_mat4(eye, eye + dir, Vec3::Y);
        let mirrored = mirrored_view(view, &wall);
        let oblique = oblique_projection(projection(), clip_plane_in_view(mirrored, &wall));
        let on_plane = [
            hit,
            hit + wall.right() * 0.3 + Vec3::Y * 0.2,
            hit - wall.right() * 0.5 - Vec3::Y * 0.4,
        ];
        let mirrored_eye = Vec3::new(0.0, 1.7, -16.0);
        let mirrored_dir = Vec3::new(dir.x, dir.y, -dir.z);
        let between = mirrored_eye + mirrored_dir * 3.0;
        let beyond = hit + mirrored_dir * 5.0;

        for point in on_plane {
            let view_clip = oblique * mirrored.transform_point3(point).extend(1.0);

            assert!(
                view_clip.w > 0.0,
                "{point:?} is in front of the mirrored camera"
            );
            assert!(
                (view_clip.z / view_clip.w - 1.0).abs() < TOLERANCE,
                "{point:?} has depth {}",
                view_clip.z / view_clip.w
            );
        }
        let between_clip = oblique * mirrored.transform_point3(between).extend(1.0);
        let beyond_clip = oblique * mirrored.transform_point3(beyond).extend(1.0);
        assert!(
            between_clip.w - between_clip.z < 0.0,
            "a point between the mirrored camera and the plane is clipped: {between_clip:?}"
        );
        assert!(
            beyond_clip.w - beyond_clip.z > 0.0,
            "a point beyond the plane is kept: {beyond_clip:?}"
        );
    }

    proptest! {
        #[test]
        fn oblique_projection_clips_points_on_the_mirrored_cameras_side(
            through in (-3.0f32..3.0, -2.0f32..2.0, -40.0f32..-3.0),
            tilt in (-0.4f32..0.4, -0.4f32..0.4),
            point in (-5.0f32..5.0, -5.0f32..5.0, -60.0f32..-0.2),
        ) {
            let through = Vec3::new(through.0, through.1, through.2);
            let normal = Vec3::new(tilt.0, tilt.1, -1.0).normalize();
            let plane = clip_plane_through(through, normal);
            let point = Vec3::new(point.0, point.1, point.2);
            let side = plane.dot(point.extend(1.0));
            prop_assume!(side.abs() > 0.05);

            let clip = oblique_projection(projection(), plane) * point.extend(1.0);

            let past_near = clip.w - clip.z;
            if side < 0.0 {
                prop_assert!(past_near < 0.0, "{point:?} is on the camera's side but is not clipped ({past_near})");
            } else {
                prop_assert!(past_near > 0.0, "{point:?} is beyond the plane but is clipped ({past_near})");
            }
        }
    }
}

//! The view a game hands the renderer: where the eye is and how it looks out.

use glam::{Mat4, Vec3};

/// How a camera looks out: vertical field of view and near plane. There is no far
/// plane; depth is reversed (near at 1, infinity at 0).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Lens {
    /// Radians.
    pub vertical_fov: f32,
    /// Metres.
    pub near: f32,
}

impl Lens {
    /// The view projection for a viewport of the given `aspect` (width over height).
    ///
    /// # Panics
    /// In debug builds, when the field of view is outside `(0, pi)`, the near plane is not
    /// positive, or `aspect` is not finite and positive.
    pub fn projection(self, aspect: f32) -> Mat4 {
        debug_assert!(
            self.fov_is_valid(),
            "vertical field of view must be inside (0, pi): {}",
            self.vertical_fov
        );
        debug_assert!(
            self.near_is_valid(),
            "near plane must be positive: {}",
            self.near
        );
        debug_assert!(
            aspect_is_valid(aspect),
            "aspect must be finite and positive: {aspect}"
        );
        self.build(aspect)
    }

    /// [`Self::projection`], or `None` when the field of view, near plane or `aspect` is
    /// unusable (outside the ranges `projection` documents, or not finite).
    pub fn try_projection(self, aspect: f32) -> Option<Mat4> {
        (self.fov_is_valid() && self.near_is_valid() && aspect_is_valid(aspect))
            .then(|| self.build(aspect))
    }

    fn fov_is_valid(self) -> bool {
        self.vertical_fov > 0.0 && self.vertical_fov < std::f32::consts::PI
    }

    fn near_is_valid(self) -> bool {
        self.near > 0.0 && self.near.is_finite()
    }

    fn build(self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective_infinite_reverse(
            self.vertical_fov,
            aspect,
            self.near,
        )
    }
}

fn aspect_is_valid(aspect: f32) -> bool {
    aspect.is_finite() && aspect > 0.0
}

/// A camera as the renderer takes it: the world-to-view matrix, the eye position and
/// the lens.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ViewCamera {
    pub view: Mat4,
    pub eye: Vec3,
    pub lens: Lens,
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec4;
    use glam::camera::rh::proj::directx::perspective;
    use proptest::prelude::*;

    const NEAR: f32 = 0.01;
    const FOV_Y: f32 = 75.0 * std::f32::consts::PI / 180.0;
    const ASPECT: f32 = 16.0 / 9.0;
    const RANGE: f32 = 400.0;
    const GAP: f32 = 0.05;

    fn lens() -> Lens {
        Lens {
            vertical_fov: FOV_Y,
            near: NEAR,
        }
    }

    /// The view-space ray direction (z = -1) through a pixel's NDC position.
    fn ray_through(ndc_x: f32, ndc_y: f32) -> Vec3 {
        let half_height = (FOV_Y * 0.5).tan();
        Vec3::new(ndc_x * half_height * ASPECT, ndc_y * half_height, -1.0)
    }

    fn depth_of(proj: Mat4, view_space: Vec3) -> f32 {
        let clip = proj * view_space.extend(1.0);
        clip.z / clip.w
    }

    proptest! {
        #[test]
        fn quads_0_05_m_apart_at_400_m_keep_their_order_in_f32_depth(
            ndc_x in -1.0f32..1.0,
            ndc_y in -1.0f32..1.0,
            tilt in 0.0f32..(std::f32::consts::FRAC_PI_3),
            heading in 0.0f32..std::f32::consts::TAU,
        ) {
            let proj = lens().projection(ASPECT);
            // The planes' normal points away from the camera; at zero tilt they face it.
            let normal = Vec3::new(
                tilt.sin() * heading.cos(),
                tilt.sin() * heading.sin(),
                -tilt.cos(),
            );
            let ray = ray_through(ndc_x, ndc_y);
            let facing = normal.dot(ray) / ray.length();
            // Skip rays that graze the plane; the depth gap is real there but the
            // question is no longer about the lens.
            prop_assume!(facing >= 0.3);
            let along_normal = RANGE * tilt.cos();
            let far_point = ray * (along_normal / normal.dot(ray));
            let near_point = ray * ((along_normal - GAP) / normal.dot(ray));

            let near_depth = depth_of(proj, near_point);
            let far_depth = depth_of(proj, far_point);

            prop_assert!(
                near_depth > far_depth,
                "nearer {near_depth:e} is not above farther {far_depth:e}"
            );
        }
    }

    #[test]
    fn the_old_24_bit_projection_cannot_separate_them() {
        let old = perspective(FOV_Y, ASPECT, 0.05, 500.0);
        let quantise = |depth: f32| (depth.clamp(0.0, 1.0) * 16_777_215.0).round();

        let nearer = quantise(depth_of(old, Vec3::new(0.0, 0.0, -(RANGE - GAP))));
        let farther = quantise(depth_of(old, Vec3::new(0.0, 0.0, -RANGE)));

        assert_eq!(nearer, farther);
    }

    #[test]
    fn depth_one_and_one_half_unproject_to_finite_points_on_the_view_ray() {
        let proj = lens().projection(ASPECT);
        let inverse = proj.inverse();

        for (ndc_x, ndc_y) in [(0.0, 0.0), (0.6, -0.4), (-1.0, 1.0), (1.0, 1.0)] {
            let ray = ray_through(ndc_x, ndc_y);

            let at_near = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
            let at_half = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.5));

            assert!(
                at_near.is_finite() && at_half.is_finite(),
                "{ndc_x},{ndc_y}"
            );
            assert!(
                at_near.distance(ray * NEAR) < 1e-5,
                "{ndc_x},{ndc_y}: {at_near:?} vs {:?}",
                ray * NEAR
            );
            assert!(
                at_half.distance(ray * (2.0 * NEAR)) < 1e-5,
                "{ndc_x},{ndc_y}: {at_half:?} vs {:?}",
                ray * 2.0 * NEAR
            );
        }
    }

    #[test]
    fn near_maps_to_depth_one_and_far_toward_zero() {
        let proj = lens().projection(ASPECT);

        let on_near = depth_of(proj, Vec3::new(0.0, 0.0, -NEAR));
        let doubled = depth_of(proj, Vec3::new(0.0, 0.0, -2.0 * NEAR));
        let km = depth_of(proj, Vec3::new(0.0, 0.0, -1_000.0));
        let far_away = depth_of(proj, Vec3::new(0.0, 0.0, -1_000_000.0));

        assert!((on_near - 1.0).abs() < 1e-6, "{on_near}");
        assert!((doubled - 0.5).abs() < 1e-6, "{doubled}");
        assert!(km > far_away, "{km} vs {far_away}");
        assert!(far_away > 0.0, "{far_away}");
        assert!((far_away - NEAR / 1_000_000.0).abs() < 1e-12, "{far_away}");
    }

    // `debug_assert!` carries these checks, and nextest runs debug builds. The expected text
    // is the message the asserts must carry, so the stub's `todo!` does not satisfy them.
    #[test]
    #[should_panic(expected = "near plane must be positive")]
    fn a_zero_near_plane_is_refused() {
        let _ = Lens {
            vertical_fov: FOV_Y,
            near: 0.0,
        }
        .projection(ASPECT);
    }

    #[test]
    #[should_panic(expected = "vertical field of view must be inside (0, pi)")]
    fn a_zero_field_of_view_is_refused() {
        let _ = Lens {
            vertical_fov: 0.0,
            near: NEAR,
        }
        .projection(ASPECT);
    }

    #[test]
    #[should_panic(expected = "vertical field of view must be inside (0, pi)")]
    fn a_half_turn_field_of_view_is_refused() {
        let _ = Lens {
            vertical_fov: std::f32::consts::PI,
            near: NEAR,
        }
        .projection(ASPECT);
    }

    #[test]
    #[should_panic(expected = "aspect must be finite and positive")]
    fn a_zero_aspect_is_refused() {
        let _ = lens().projection(0.0);
    }

    #[test]
    #[should_panic(expected = "aspect must be finite and positive")]
    fn a_nan_aspect_is_refused() {
        let _ = lens().projection(f32::NAN);
    }

    #[test]
    fn unprojecting_depth_zero_is_not_finite_but_the_sky_threshold_depth_is() {
        // The ambient-occlusion shader skips depth at or below this; sky is cleared to 0.
        const SKY_DEPTH: f32 = 0.0001;
        let inverse = lens().projection(ASPECT).inverse();

        let sky = inverse.project_point3(Vec3::new(0.3, -0.2, 0.0));
        let at_threshold = inverse.project_point3(Vec3::new(0.3, -0.2, SKY_DEPTH));

        assert!(!sky.is_finite(), "{sky:?}");
        assert!(at_threshold.is_finite(), "{at_threshold:?}");
        assert!(
            (at_threshold.z + NEAR / SKY_DEPTH).abs() < 1.0,
            "{at_threshold:?}"
        );
    }

    #[test]
    fn the_projection_matches_the_golden_infinite_reversed_matrix() {
        // 45 degrees at 16:9 with a 0.1 m near plane, as the strategy camera draws.
        let golden = Mat4::from_cols_array_2d(&[
            [1.357_995, 0.0, 0.0, 0.0],
            [0.0, 2.414_213_4, 0.0, 0.0],
            [0.0, 0.0, 0.0, -1.0],
            [0.0, 0.0, 0.1, 0.0],
        ]);

        let proj = Lens {
            vertical_fov: 45.0_f32.to_radians(),
            near: 0.1,
        }
        .projection(16.0 / 9.0);

        assert!(
            proj.abs_diff_eq(golden, 1e-5),
            "actual {proj:?}\nexpected {golden:?}"
        );
    }

    #[test]
    fn the_projection_scales_x_by_the_aspect_and_y_by_the_field_of_view() {
        let proj = lens().projection(ASPECT);
        let focal = 1.0 / (FOV_Y * 0.5).tan();

        assert!((proj.y_axis.y - focal).abs() < 1e-5, "{}", proj.y_axis.y);
        assert!(
            (proj.x_axis.x - focal / ASPECT).abs() < 1e-5,
            "{}",
            proj.x_axis.x
        );
        assert_eq!(proj.col(2).w, -1.0);
        assert_eq!(
            proj.row(3),
            Vec4::new(0.0, 0.0, -1.0, 0.0),
            "w is the view distance"
        );
    }
}

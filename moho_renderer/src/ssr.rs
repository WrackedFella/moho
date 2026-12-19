//! Screen-space reflections: quality levels, the trace target's size, the camera uniform and
//! the pure hit rule the trace shader mirrors.

use glam::{Mat4, Vec3};

use crate::gpu_types::SsrGpu;

/// How much of the screen-space reflection work runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SsrQuality {
    Off,
    Low,
    High,
}

impl SsrQuality {
    /// Maps the stored setting: 0 Off, 1 Low, 2 High; any other value gives High.
    pub(crate) fn from_u8(_value: u8) -> Self {
        Self::Off
    }
}

/// Size of the trace target for a `width` x `height` frame: full size at High, half size
/// (at least 1x1) at Low, none when Off.
pub(crate) fn trace_extent(_width: u32, _height: u32, _quality: SsrQuality) -> Option<(u32, u32)> {
    Some((1, 1))
}

/// The uniform the trace and composite passes read for the camera the main pass used.
pub(crate) fn ssr_uniform(
    _view_proj: Mat4,
    _cam_pos: Vec3,
    _view_height: Option<f32>,
    _quality: SsrQuality,
) -> SsrGpu {
    SsrGpu {
        view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        inv_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
        cam_pos: [0.0; 4],
    }
}

/// Whether one march step hits the surface the depth buffer holds. `depth` is the buffer
/// value (reversed-Z: 0 is the sky), `surface_distance` the buffer surface's distance from the
/// eye in metres, `ray_distance` the step's distance from the eye, and `thickness` how far
/// behind the surface a step still counts.
pub(crate) fn step_hits(
    _depth: f32,
    _surface_distance: f32,
    _ray_distance: f32,
    _thickness: f32,
) -> bool {
    true
}

/// One full-screen pass of the reflection system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SsrPass {
    Trace,
    Composite,
}

/// The GPU reflection passes: trace into a texture, then composite into the HDR target.
pub(crate) struct SsrSystem;

impl SsrSystem {
    /// The passes a frame runs at `quality`, in order; none when Off.
    pub(crate) fn passes(_quality: SsrQuality) -> Vec<SsrPass> {
        vec![SsrPass::Trace, SsrPass::Composite]
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A reversed-Z infinite perspective camera at `eye` looking at the origin.
    fn camera_view_proj(eye: Vec3) -> Mat4 {
        let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
        let proj =
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.1);
        proj * view
    }

    #[test]
    fn high_traces_at_full_size() {
        assert_eq!(
            trace_extent(1920, 1080, SsrQuality::High),
            Some((1920, 1080))
        );
        assert_eq!(trace_extent(7, 3, SsrQuality::High), Some((7, 3)));
    }

    #[test]
    fn low_traces_at_half_size_floored_to_one() {
        assert_eq!(trace_extent(1920, 1080, SsrQuality::Low), Some((960, 540)));
        assert_eq!(trace_extent(7, 3, SsrQuality::Low), Some((3, 1)));
        assert_eq!(trace_extent(1, 1, SsrQuality::Low), Some((1, 1)));
        assert_eq!(trace_extent(1, 800, SsrQuality::Low), Some((1, 400)));
    }

    #[test]
    fn off_has_no_trace_target() {
        assert_eq!(trace_extent(1920, 1080, SsrQuality::Off), None);
        assert_eq!(trace_extent(1, 1, SsrQuality::Off), None);
    }

    #[test]
    fn from_u8_maps_the_stored_setting() {
        assert_eq!(SsrQuality::from_u8(0), SsrQuality::Off);
        assert_eq!(SsrQuality::from_u8(1), SsrQuality::Low);
        assert_eq!(SsrQuality::from_u8(2), SsrQuality::High);
        assert_eq!(SsrQuality::from_u8(3), SsrQuality::High);
        assert_eq!(SsrQuality::from_u8(u8::MAX), SsrQuality::High);
    }

    #[test]
    fn off_skips_both_passes() {
        assert_eq!(SsrSystem::passes(SsrQuality::Off), vec![]);
    }

    #[test]
    fn low_and_high_trace_then_composite() {
        for quality in [SsrQuality::Low, SsrQuality::High] {
            assert_eq!(
                SsrSystem::passes(quality),
                vec![SsrPass::Trace, SsrPass::Composite],
                "{quality:?}"
            );
        }
    }

    #[test]
    fn sky_depth_never_hits() {
        for ray_distance in [0.1, 10.0, 1.0e6] {
            for thickness in [0.0, 0.5, 100.0] {
                assert!(
                    !step_hits(0.0, f32::MAX, ray_distance, thickness),
                    "ray at {ray_distance} m, thickness {thickness}"
                );
                assert!(
                    !step_hits(-0.0, 10.0, ray_distance, thickness),
                    "negative zero depth is still the sky"
                );
            }
        }
    }

    #[test]
    fn a_step_just_behind_a_surface_hits_and_one_in_front_or_far_behind_does_not() {
        let depth = 0.05;

        assert!(
            step_hits(depth, 10.0, 10.2, 0.5),
            "behind by less than thickness"
        );
        assert!(!step_hits(depth, 10.0, 9.0, 0.5), "in front of the surface");
        assert!(
            !step_hits(depth, 10.0, 11.0, 0.5),
            "behind by more than thickness"
        );
    }

    #[test]
    fn uniform_carries_the_camera_position_and_the_height_cut() {
        let view_proj = Mat4::IDENTITY;

        let capped = ssr_uniform(
            view_proj,
            Vec3::new(1.0, 2.0, 3.0),
            Some(12.5),
            SsrQuality::High,
        );
        let uncapped = ssr_uniform(view_proj, Vec3::new(1.0, 2.0, 3.0), None, SsrQuality::High);

        assert_eq!(capped.cam_pos, [1.0, 2.0, 3.0, 12.5]);
        assert_eq!(
            uncapped.cam_pos,
            [1.0, 2.0, 3.0, crate::gpu_types::view_height_uniform(None)]
        );
    }

    #[test]
    fn uniform_view_proj_is_the_camera_matrix_the_main_pass_used() {
        let view_proj = camera_view_proj(Vec3::new(3.0, 2.0, 5.0));

        let uniform = ssr_uniform(view_proj, Vec3::new(3.0, 2.0, 5.0), None, SsrQuality::Low);

        assert_eq!(uniform.view_proj, view_proj.to_cols_array_2d());
    }

    proptest! {
        /// The trace reconstructs world positions with `inv_view_proj`, so it must undo the
        /// `view_proj` the main pass projected with.
        #[test]
        fn uniform_inverse_round_trips_a_world_point(
            x in -20.0f32..20.0,
            y in -20.0f32..20.0,
            z in -20.0f32..20.0,
        ) {
            let eye = Vec3::new(3.0, 2.0, 5.0);
            let view_proj = camera_view_proj(eye);
            let point = Vec3::new(x, y, z);
            let uniform = ssr_uniform(view_proj, eye, None, SsrQuality::High);
            let inverse = Mat4::from_cols_array_2d(&uniform.inv_view_proj);
            let clip = view_proj * point.extend(1.0);
            prop_assume!(clip.w.abs() > 0.5);

            let back = inverse * clip;
            let world = back.truncate() / back.w;

            prop_assert!(
                world.abs_diff_eq(point, 5.0e-2),
                "{world:?} != {point:?}"
            );
        }
    }
}

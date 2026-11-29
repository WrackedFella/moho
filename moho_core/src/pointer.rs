//! Turns a screen point into a world ray, and a world point into a screen point.

use glam::{Mat4, UVec2, Vec2, Vec3};

/// A half-line in world space.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    /// Unit length.
    pub direction: Vec3,
}

/// The world ray through `point`, in physical pixels from the top-left of a `viewport`.
///
/// `proj` must map depth to `0..1` (`glam::camera::rh::proj::directx`).
/// Returns `None` for a zero-sized viewport or non-finite input.
pub fn screen_ray(view: Mat4, proj: Mat4, viewport: UVec2, point: Vec2) -> Option<Ray> {
    if viewport.cmpeq(UVec2::ZERO).any() {
        return None;
    }
    let view_proj = proj * view;
    if !view_proj.is_finite() {
        return None;
    }
    let inverse = view_proj.inverse();
    if !inverse.is_finite() {
        return None;
    }
    let ndc_x = point.x / viewport.x as f32 * 2.0 - 1.0;
    let ndc_y = 1.0 - point.y / viewport.y as f32 * 2.0;
    let near = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
    let far = inverse.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
    let direction = (far - near).try_normalize()?;
    Some(Ray {
        origin: near,
        direction,
    })
}

/// Where a world point lands in a viewport, in the viewport's own units (logical
/// points for a HUD), from its top left, y down.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ScreenPoint {
    /// In front of the camera, inside the view and between the near and far planes.
    OnScreen(Vec2),
    /// In front of the camera's plane but outside the view: beside it, nearer than
    /// near or beyond far. The point is where it would land; it may lie off the
    /// viewport.
    OffScreen(Vec2),
    /// On or behind the camera's plane: no screen point.
    Behind,
}

/// Where `world` lands in a `viewport`, the inverse of the mapping in [`screen_ray`].
///
/// `proj` must map depth to `0..1` (`glam::camera::rh::proj::directx`). `viewport`
/// is in the units the result is wanted in (logical points for a HUD) and may be
/// fractional.
///
/// Pass the camera that is drawn, not the simulated one: an interpolated camera
/// differs from the last simulated one, and a mark projected with the latter lags
/// the scene it marks.
///
/// Returns `None` for a viewport side that is not finite and positive, or for
/// non-finite input.
pub fn world_to_screen(view: Mat4, proj: Mat4, viewport: Vec2, world: Vec3) -> Option<ScreenPoint> {
    if !viewport.is_finite() || viewport.cmple(Vec2::ZERO).any() {
        return None;
    }
    // A non-finite `view`, `proj` or `world` makes `clip` non-finite: NaN and infinity
    // survive the products and sums, even against a zero.
    let clip = proj * view * world.extend(1.0);
    if !clip.is_finite() {
        return None;
    }
    if clip.w <= 0.0 {
        return Some(ScreenPoint::Behind);
    }
    let ndc = clip.truncate() / clip.w;
    let point = Vec2::new(
        (ndc.x + 1.0) * 0.5 * viewport.x,
        (1.0 - ndc.y) * 0.5 * viewport.y,
    );
    let in_view = ndc.x.abs() <= 1.0 && ndc.y.abs() <= 1.0 && (0.0..=1.0).contains(&ndc.z);
    Some(if in_view {
        ScreenPoint::OnScreen(point)
    } else {
        ScreenPoint::OffScreen(point)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::camera::rh::{proj::directx::perspective, view::look_at_mat4};
    use proptest::prelude::*;

    const NEAR: f32 = 0.1;
    const FAR: f32 = 500.0;
    const FOV_Y: f32 = std::f32::consts::FRAC_PI_3;

    fn camera(eye: Vec3, forward: Vec3, viewport: UVec2) -> (Mat4, Mat4) {
        let view = look_at_mat4(eye, eye + forward, Vec3::Y);
        let aspect = viewport.x as f32 / viewport.y as f32;
        (view, perspective(FOV_Y, aspect, NEAR, FAR))
    }

    fn pixel_of(world: Vec3, view: Mat4, proj: Mat4, viewport: UVec2) -> Vec2 {
        let ndc = (proj * view).project_point3(world);
        Vec2::new(
            (ndc.x + 1.0) * 0.5 * viewport.x as f32,
            (1.0 - ndc.y) * 0.5 * viewport.y as f32,
        )
    }

    fn distance_to_line(ray: Ray, point: Vec3) -> f32 {
        (point - ray.origin).cross(ray.direction).length()
    }

    #[test]
    fn screen_centre_ray_runs_along_forward() {
        let viewport = UVec2::new(1280, 720);
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let forward = Vec3::new(0.3, -0.2, -1.0).normalize();
        let (view, proj) = camera(eye, forward, viewport);

        let ray = screen_ray(view, proj, viewport, Vec2::new(640.0, 360.0)).expect("ray");

        assert!(
            ray.direction.distance(forward) < 1e-4,
            "{:?} vs {forward:?}",
            ray.direction
        );
    }

    #[test]
    fn corner_ray_runs_along_the_frustum_edge() {
        let viewport = UVec2::new(1280, 720);
        let eye = Vec3::new(-4.0, 1.5, 8.0);
        let forward = Vec3::new(-0.4, -0.1, -1.0).normalize();
        let (view, proj) = camera(eye, forward, viewport);
        let half_height = (FOV_Y * 0.5).tan();
        let half_width = half_height * 1280.0 / 720.0;
        let corners = [
            (
                Vec2::new(0.0, 0.0),
                Vec3::new(-half_width, half_height, -1.0),
            ),
            (
                Vec2::new(1280.0, 0.0),
                Vec3::new(half_width, half_height, -1.0),
            ),
            (
                Vec2::new(0.0, 720.0),
                Vec3::new(-half_width, -half_height, -1.0),
            ),
            (
                Vec2::new(1280.0, 720.0),
                Vec3::new(half_width, -half_height, -1.0),
            ),
        ];

        for (point, view_space_edge) in corners {
            let ray = screen_ray(view, proj, viewport, point).expect("ray");
            let expected = view
                .inverse()
                .transform_vector3(view_space_edge)
                .normalize();

            assert!(
                ray.direction.distance(expected) < 1e-4,
                "{point:?}: {:?} vs {expected:?}",
                ray.direction
            );
        }
    }

    #[test]
    fn ray_starts_within_the_near_distance_of_the_eye() {
        let viewport = UVec2::new(1280, 720);
        let eye = Vec3::new(10.0, 20.0, -5.0);
        let forward = Vec3::new(1.0, -0.5, 0.2).normalize();
        let (view, proj) = camera(eye, forward, viewport);

        for point in [
            Vec2::new(640.0, 360.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(1280.0, 720.0),
        ] {
            let ray = screen_ray(view, proj, viewport, point).expect("ray");
            let offset = ray.origin - eye;

            assert!(
                (offset.dot(forward) - NEAR).abs() < 1e-4,
                "{point:?}: depth {}",
                offset.dot(forward)
            );
            assert!(offset.length() < NEAR * 2.0, "{point:?}");
        }
    }

    proptest! {
        #[test]
        fn ray_passes_through_the_point_drawn_at_that_pixel(
            eye in prop::array::uniform3(-100.0f32..100.0),
            yaw in -3.1f32..3.1,
            pitch in -1.2f32..1.2,
            ndc_x in -0.9f32..0.9,
            ndc_y in -0.9f32..0.9,
            depth in 1.0f32..100.0,
        ) {
            let viewport = UVec2::new(1280, 720);
            let eye = Vec3::from_array(eye);
            let forward = Vec3::new(
                yaw.sin() * pitch.cos(),
                pitch.sin(),
                -yaw.cos() * pitch.cos(),
            );
            let (view, proj) = camera(eye, forward, viewport);
            let half_height = (FOV_Y * 0.5).tan() * depth;
            let half_width = half_height * 1280.0 / 720.0;
            let world = view
                .inverse()
                .transform_point3(Vec3::new(ndc_x * half_width, ndc_y * half_height, -depth));
            let pixel = pixel_of(world, view, proj, viewport);

            let ray = screen_ray(view, proj, viewport, pixel).expect("ray");

            let miss = distance_to_line(ray, world) / world.distance(eye);
            prop_assert!(miss < 1e-3, "missed by {miss} relative");
            prop_assert!((ray.direction.length() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn same_point_at_any_viewport_size() {
        let eye = Vec3::new(2.0, 3.0, 4.0);
        let forward = Vec3::new(0.1, -0.3, -1.0).normalize();
        let world = eye + view_offset(forward, Vec3::new(0.5, 0.3, -10.0));
        let sixteen_by_nine = UVec2::new(1280, 720);

        for (viewport, projected_for) in [
            (UVec2::new(1280, 720), UVec2::new(1280, 720)),
            (UVec2::new(2560, 1440), UVec2::new(2560, 1440)),
            (UVec2::new(1000, 1000), UVec2::new(1000, 1000)),
            (UVec2::new(1000, 1000), sixteen_by_nine),
        ] {
            let (view, proj) = camera(eye, forward, projected_for);
            let pixel = pixel_of(world, view, proj, viewport);

            let ray = screen_ray(view, proj, viewport, pixel).expect("ray");

            assert!((ray.direction.length() - 1.0).abs() < 1e-4, "{viewport:?}");
            let miss = distance_to_line(ray, world) / world.distance(eye);
            assert!(miss < 1e-3, "{viewport:?}: missed by {miss} relative");
        }
    }

    fn view_offset(forward: Vec3, view_space: Vec3) -> Vec3 {
        look_at_mat4(Vec3::ZERO, forward, Vec3::Y)
            .inverse()
            .transform_vector3(view_space)
    }

    #[test]
    fn zero_viewport_has_no_ray() {
        let (view, proj) = camera(Vec3::ZERO, Vec3::NEG_Z, UVec2::new(1280, 720));

        for viewport in [UVec2::new(0, 720), UVec2::new(1280, 0), UVec2::ZERO] {
            assert_eq!(
                screen_ray(view, proj, viewport, Vec2::new(10.0, 10.0)),
                None,
                "{viewport:?}"
            );
        }
    }

    #[test]
    fn non_finite_point_has_no_ray() {
        let viewport = UVec2::new(1280, 720);
        let (view, proj) = camera(Vec3::ZERO, Vec3::NEG_Z, viewport);
        let inside = Vec2::new(10.0, 10.0);
        let mut nan_view = view;
        nan_view.w_axis.x = f32::NAN;
        let mut nan_proj = proj;
        nan_proj.x_axis.x = f32::NAN;
        let cases = [
            ("NaN point", view, proj, Vec2::new(f32::NAN, 10.0)),
            ("infinite point", view, proj, Vec2::new(10.0, f32::INFINITY)),
            ("NaN view", nan_view, proj, inside),
            ("NaN projection", view, nan_proj, inside),
            ("singular projection", view, Mat4::ZERO, inside),
        ];

        for (name, view, proj, point) in cases {
            assert_eq!(screen_ray(view, proj, viewport, point), None, "{name}");
        }
    }

    const VIEWPORT: UVec2 = UVec2::new(1280, 720);

    fn along_z() -> (Mat4, Mat4) {
        camera(Vec3::ZERO, Vec3::Z, VIEWPORT)
    }

    fn viewport_vec() -> Vec2 {
        Vec2::new(1280.0, 720.0)
    }

    fn near(a: Vec2, b: Vec2) -> bool {
        a.distance(b) < 1e-2
    }

    proptest! {
        #[test]
        fn a_projected_point_lies_on_the_ray_through_it(
            eye in prop::array::uniform3(-100.0f32..100.0),
            yaw in -3.1f32..3.1,
            pitch in -1.2f32..1.2,
            ndc_x in -0.9f32..0.9,
            ndc_y in -0.9f32..0.9,
            depth in 1.0f32..100.0,
        ) {
            let eye = Vec3::from_array(eye);
            let forward = Vec3::new(
                yaw.sin() * pitch.cos(),
                pitch.sin(),
                -yaw.cos() * pitch.cos(),
            );
            let (view, proj) = camera(eye, forward, VIEWPORT);
            let half_height = (FOV_Y * 0.5).tan() * depth;
            let half_width = half_height * 1280.0 / 720.0;
            let world = view
                .inverse()
                .transform_point3(Vec3::new(ndc_x * half_width, ndc_y * half_height, -depth));

            let projected = world_to_screen(view, proj, viewport_vec(), world);

            let Some(ScreenPoint::OnScreen(point)) = projected else {
                return Err(TestCaseError::fail(format!("not on screen: {projected:?}")));
            };
            let ray = screen_ray(view, proj, VIEWPORT, point).expect("ray");
            let miss = distance_to_line(ray, world) / world.distance(eye);
            prop_assert!(miss < 1e-3, "missed by {miss} relative");
        }
    }

    #[test]
    fn a_point_ahead_inside_the_view_is_on_screen() {
        let (view, proj) = along_z();
        let world = Vec3::new(1.0, 1.0, 10.0);
        let expected = pixel_of(world, view, proj, VIEWPORT);

        let projected = world_to_screen(view, proj, viewport_vec(), world);

        match projected {
            Some(ScreenPoint::OnScreen(point)) => {
                assert!(near(point, expected), "{point:?} vs {expected:?}");
            }
            other => panic!("expected OnScreen, got {other:?}"),
        }
    }

    #[test]
    fn a_hand_computed_point_lands_where_the_arithmetic_says() {
        // 60 degree vertical FOV at 16:9: at depth 10 the half height is 10 * tan(30) = 5.774
        // and the half width 10.264; the camera's right is -X looking along +Z. The point has
        // ndc (-0.5, 0.5), so it lands a quarter across and a quarter down: (160, 90).
        let viewport = Vec2::new(640.0, 360.0);
        let view = look_at_mat4(Vec3::ZERO, Vec3::Z, Vec3::Y);
        let proj = perspective(FOV_Y, 16.0 / 9.0, NEAR, FAR);
        let world = Vec3::new(5.132, 2.887, 10.0);

        let projected = world_to_screen(view, proj, viewport, world);

        match projected {
            Some(ScreenPoint::OnScreen(point)) => assert!(
                point.distance(Vec2::new(160.0, 90.0)) < 0.05,
                "{point:?} vs (160, 90)"
            ),
            other => panic!("expected OnScreen, got {other:?}"),
        }
    }

    #[test]
    fn a_point_ahead_outside_the_view_is_off_screen() {
        let (view, proj) = along_z();
        let beside = Vec3::new(100.0, 0.0, 10.0);
        let above = Vec3::new(0.0, 100.0, 10.0);
        let beyond_far = Vec3::new(0.0, 0.0, FAR + 100.0);
        let nearer_than_near = Vec3::new(0.0, 0.0, NEAR * 0.5);

        for (name, world) in [
            ("beside", beside),
            ("above", above),
            ("beyond far", beyond_far),
            ("nearer than near", nearer_than_near),
        ] {
            let expected = pixel_of(world, view, proj, VIEWPORT);

            let projected = world_to_screen(view, proj, viewport_vec(), world);

            match projected {
                Some(ScreenPoint::OffScreen(point)) => {
                    assert!(near(point, expected), "{name}: {point:?} vs {expected:?}");
                }
                other => panic!("{name}: expected OffScreen, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_point_behind_the_camera_is_behind() {
        let (view, proj) = along_z();

        for (name, world) in [
            ("behind", Vec3::new(0.0, 0.0, -5.0)),
            ("behind and aside", Vec3::new(3.0, -2.0, -0.5)),
            ("on the eye's plane", Vec3::new(3.0, 2.0, 0.0)),
            ("at the eye", Vec3::ZERO),
        ] {
            assert_eq!(
                world_to_screen(view, proj, viewport_vec(), world),
                Some(ScreenPoint::Behind),
                "{name}"
            );
        }
    }

    #[test]
    fn a_bad_viewport_or_non_finite_input_projects_to_none() {
        let (view, proj) = along_z();
        let world = Vec3::new(0.0, 0.0, 10.0);
        let mut nan_view = view;
        nan_view.w_axis.x = f32::NAN;
        let mut nan_proj = proj;
        nan_proj.x_axis.x = f32::NAN;
        let good = viewport_vec();
        let cases = [
            ("zero width", view, proj, Vec2::new(0.0, 720.0), world),
            ("zero height", view, proj, Vec2::new(1280.0, 0.0), world),
            (
                "negative width",
                view,
                proj,
                Vec2::new(-1280.0, 720.0),
                world,
            ),
            (
                "negative height",
                view,
                proj,
                Vec2::new(1280.0, -720.0),
                world,
            ),
            ("NaN width", view, proj, Vec2::new(f32::NAN, 720.0), world),
            ("NaN height", view, proj, Vec2::new(1280.0, f32::NAN), world),
            (
                "infinite width",
                view,
                proj,
                Vec2::new(f32::INFINITY, 720.0),
                world,
            ),
            (
                "infinite height",
                view,
                proj,
                Vec2::new(1280.0, f32::INFINITY),
                world,
            ),
            (
                "NaN world",
                view,
                proj,
                good,
                Vec3::new(f32::NAN, 0.0, 10.0),
            ),
            (
                "infinite world",
                view,
                proj,
                good,
                Vec3::new(0.0, f32::INFINITY, 10.0),
            ),
            ("NaN view", nan_view, proj, good, world),
            ("NaN projection", view, nan_proj, good, world),
        ];

        for (name, view, proj, viewport, world) in cases {
            assert_eq!(world_to_screen(view, proj, viewport, world), None, "{name}");
        }
    }

    #[test]
    fn the_view_volume_boundaries_are_on_screen_and_just_beyond_are_off() {
        // With identity matrices the world point is the ndc point (w stays 1).
        let on = |x: f32, y: f32, z: f32| {
            world_to_screen(
                Mat4::IDENTITY,
                Mat4::IDENTITY,
                viewport_vec(),
                Vec3::new(x, y, z),
            )
        };
        let inside = [
            ("right edge", (1.0, 0.0, 0.5)),
            ("left edge", (-1.0, 0.0, 0.5)),
            ("top edge", (0.0, 1.0, 0.5)),
            ("bottom edge", (0.0, -1.0, 0.5)),
            ("near plane", (0.0, 0.0, 0.0)),
            ("far plane", (0.0, 0.0, 1.0)),
        ];
        let outside = [
            ("past right", (1.001, 0.0, 0.5)),
            ("past left", (-1.001, 0.0, 0.5)),
            ("past top", (0.0, 1.001, 0.5)),
            ("past bottom", (0.0, -1.001, 0.5)),
            ("before near", (0.0, 0.0, -0.001)),
            ("past far", (0.0, 0.0, 1.001)),
        ];

        for (name, (x, y, z)) in inside {
            assert!(
                matches!(on(x, y, z), Some(ScreenPoint::OnScreen(_))),
                "{name}: {:?}",
                on(x, y, z)
            );
        }
        for (name, (x, y, z)) in outside {
            assert!(
                matches!(on(x, y, z), Some(ScreenPoint::OffScreen(_))),
                "{name}: {:?}",
                on(x, y, z)
            );
        }
    }

    #[test]
    fn a_point_with_a_tiny_positive_w_never_returns_a_non_finite_point() {
        let proj = Mat4::from_cols(
            glam::Vec4::X,
            glam::Vec4::Y,
            glam::Vec4::new(0.0, 0.0, 1.0, 1e-30),
            glam::Vec4::ZERO,
        );

        let projected = world_to_screen(Mat4::IDENTITY, proj, viewport_vec(), Vec3::splat(0.5));

        match projected {
            None | Some(ScreenPoint::Behind) => {}
            Some(ScreenPoint::OnScreen(point) | ScreenPoint::OffScreen(point)) => {
                assert!(point.is_finite(), "{point:?}");
            }
        }
    }

    #[test]
    fn a_point_on_the_view_axis_lands_on_the_viewport_centre() {
        let eye = Vec3::new(4.0, -2.0, 7.0);
        let forward = Vec3::new(0.3, 0.2, -1.0).normalize();
        let (view, proj) = camera(eye, forward, VIEWPORT);

        for depth in [1.0, 20.0, 300.0] {
            let projected = world_to_screen(view, proj, viewport_vec(), eye + forward * depth);

            match projected {
                Some(ScreenPoint::OnScreen(point)) => {
                    assert!(near(point, Vec2::new(640.0, 360.0)), "{depth}: {point:?}");
                }
                other => panic!("{depth}: expected OnScreen, got {other:?}"),
            }
        }
    }
}

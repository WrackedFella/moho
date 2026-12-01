//! Camera initialization and configuration.
//!
//! This module provides a builder pattern for camera setup with sensible defaults
//! for the voxel terrain view. The camera configuration includes:
//! - Eye position (camera location)
//! - Center/look-at target
//! - Field of view (FOV)
//! - Near clipping plane
//!
//! # Design
//!
//! The camera is a [`ViewCamera`]: the view matrix, the eye position and the lens. The
//! renderer builds the projection from the lens and its own surface, so there is no aspect
//! ratio or far plane here.

use glam::Vec3;
use glam::camera::rh::view::look_at_mat4;
use moho_render_api::{Lens, ViewCamera};

/// Builder for camera configuration with sensible defaults.
///
/// # Examples
///
/// ```
/// use flagstone::app::camera::CameraBuilder;
///
/// // Use default camera (good view of voxel terrain)
/// let camera = CameraBuilder::default().build();
///
/// // Customize camera position
/// let camera = CameraBuilder::default()
///     .with_eye(glam::Vec3::new(50.0, 30.0, 50.0))
///     .with_center(glam::Vec3::new(0.0, 10.0, 0.0))
///     .build();
/// ```
#[derive(Debug, Clone)]
pub struct CameraBuilder {
    /// Camera position in world space
    eye: Vec3,

    /// Point the camera is looking at
    center: Vec3,

    /// Up vector (typically +Y)
    up: Vec3,

    /// Field of view in degrees
    fov_degrees: f32,

    /// Near clipping plane
    near: f32,
}

impl Default for CameraBuilder {
    /// Create a camera with default settings for voxel terrain viewing.
    ///
    /// Default position: (40, 25, 40) looking at (0, 8, 0)
    /// FOV: 45 degrees, Near: 0.1
    fn default() -> Self {
        Self {
            eye: Vec3::new(40.0, 25.0, 40.0),
            center: Vec3::new(0.0, 8.0, 0.0),
            up: Vec3::new(0.0, 1.0, 0.0),
            fov_degrees: 45.0,
            near: 0.1,
        }
    }
}

#[allow(dead_code)] // Builder API for future use
impl CameraBuilder {
    /// Create a new camera builder with default settings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the camera position (eye point).
    pub fn with_eye(mut self, eye: Vec3) -> Self {
        self.eye = eye;
        self
    }

    /// Set the look-at target (center point).
    pub fn with_center(mut self, center: Vec3) -> Self {
        self.center = center;
        self
    }

    /// Set the up vector (default is +Y).
    pub fn with_up(mut self, up: Vec3) -> Self {
        self.up = up;
        self
    }

    /// Set the field of view in degrees.
    pub fn with_fov_degrees(mut self, fov_degrees: f32) -> Self {
        self.fov_degrees = fov_degrees;
        self
    }

    /// Set the near clipping plane.
    pub fn with_near(mut self, near: f32) -> Self {
        self.near = near;
        self
    }

    /// Build the camera.
    pub fn build(self) -> ViewCamera {
        ViewCamera {
            view: look_at_mat4(self.eye, self.center, self.up),
            eye: self.eye,
            lens: Lens {
                vertical_fov: self.fov_degrees.to_radians(),
                near: self.near,
            },
        }
    }
}

/// Create a camera with default settings.
///
/// This is a convenience function equivalent to `CameraBuilder::default().build()`.
pub fn create_default_camera() -> ViewCamera {
    CameraBuilder::default().build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_camera_build_creates_matrices() {
        let ViewCamera { view, eye, lens } = CameraBuilder::default().build();
        let proj = lens.projection(16.0 / 9.0);

        // Verify matrices are not NaN or infinite
        assert!(!view.is_nan(), "View matrix should be valid");
        assert!(!proj.is_nan(), "Projection matrix should be valid");

        // Verify eye position is preserved
        assert_eq!(eye, Vec3::new(40.0, 25.0, 40.0));
    }

    #[test]
    fn test_camera_builder_customization() {
        let custom_eye = Vec3::new(100.0, 50.0, 100.0);
        let custom_center = Vec3::ZERO;
        let fov_degrees = 60.0_f32;

        let ViewCamera { view, eye, lens } = CameraBuilder::default()
            .with_eye(custom_eye)
            .with_center(custom_center)
            .with_fov_degrees(fov_degrees)
            .build();
        let proj = lens.projection(16.0 / 9.0);

        assert_eq!(eye, custom_eye);
        let center_in_view = view.transform_point3(custom_center);
        let distance = (custom_eye - custom_center).length();
        assert!(
            center_in_view.abs_diff_eq(Vec3::new(0.0, 0.0, -distance), 1e-3),
            "center in view space: {center_in_view:?}"
        );
        let expected_focal = 1.0 / (fov_degrees / 2.0).to_radians().tan();
        assert!(
            (proj.y_axis.y - expected_focal).abs() < 1e-4,
            "proj.y_axis.y = {}",
            proj.y_axis.y
        );
    }

    #[test]
    fn default_camera_looks_from_eye_at_center() {
        let ViewCamera { view, eye, .. } = create_default_camera();
        let center = Vec3::new(0.0, 8.0, 0.0);

        let eye_in_view = view.transform_point3(eye);
        let center_in_view = view.transform_point3(center);
        let distance = (eye - center).length();

        assert!(
            eye_in_view.abs_diff_eq(Vec3::ZERO, 1e-3),
            "eye in view: {eye_in_view:?}"
        );
        assert!(
            center_in_view.abs_diff_eq(Vec3::new(0.0, 0.0, -distance), 1e-3),
            "center in view: {center_in_view:?}"
        );
    }
}

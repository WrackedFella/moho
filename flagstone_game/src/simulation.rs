use crate::controller::{CameraMode, ControllerInput, PlayerController, controller_to_camera};
use glam::Vec3;
use moho_render_api::ViewCamera;

#[derive(Debug, Clone)]
pub struct SimulationController {
    pub player_controller: PlayerController,
    pub controller_input: ControllerInput,
}

impl SimulationController {
    pub fn new(position: Vec3) -> Self {
        Self {
            player_controller: PlayerController::new(position),
            controller_input: ControllerInput::default(),
        }
    }

    pub fn controller_input_mut(&mut self) -> &mut ControllerInput {
        &mut self.controller_input
    }

    /// Applies the pending input and returns the resulting camera `(view, proj, cam_pos)`.
    ///
    /// `ground_height(x, z)` is the surface height at that world column, `None` where the
    /// column is not loaded.
    pub fn apply_input(
        &mut self,
        dt: f32,
        ground_height: impl Fn(f32, f32) -> Option<f32>,
    ) -> ViewCamera {
        self.player_controller
            .apply_input(&self.controller_input, dt, ground_height);

        controller_to_camera(&self.player_controller)
    }

    pub fn position(&self) -> Vec3 {
        self.player_controller.position
    }

    pub fn yaw_pitch(&self) -> (f32, f32) {
        (self.player_controller.yaw, self.player_controller.pitch)
    }

    pub fn set_position_yaw_pitch(&mut self, pos: Vec3, yaw: f32, pitch: f32) {
        self.player_controller.position = pos;
        self.player_controller.yaw = yaw;
        self.player_controller.pitch = pitch;
    }

    pub fn set_camera_mode(&mut self, mode: CameraMode) {
        self.player_controller.camera_mode = mode;
    }

    pub fn camera_mode(&self) -> CameraMode {
        self.player_controller.camera_mode
    }

    /// Points the camera at `target`: FPS mode recomputes yaw/pitch, isometric
    /// mode recentres `rts_look_target`.
    pub fn look_at(&mut self, target: Vec3) {
        self.player_controller.look_at(target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    fn assert_vec3_near(actual: Vec3, expected: Vec3) {
        assert!(
            (actual - expected).length() < EPS,
            "expected {expected:?}, got {actual:?}"
        );
    }

    mod input {
        use super::*;

        #[test]
        fn apply_input_when_moving_forward_advances_position_and_returns_matching_camera() {
            let mut sim = SimulationController::new(Vec3::new(1.0, 2.0, 3.0));
            sim.controller_input_mut().forward = 1.0;

            let ViewCamera {
                view,
                eye: cam_pos,
                lens,
            } = sim.apply_input(0.5, |_, _| None);

            assert_vec3_near(sim.position(), Vec3::new(1.0, 2.0, 5.0));
            assert_vec3_near(cam_pos, Vec3::new(1.0, 2.0, 5.0));
            let ViewCamera {
                view: expected_view,
                eye: expected_pos,
                lens: expected_lens,
            } = controller_to_camera(&sim.player_controller);
            assert_eq!(view, expected_view);
            assert_eq!(lens, expected_lens);
            assert_eq!(cam_pos, expected_pos);
        }

        #[test]
        fn apply_input_when_isometric_keeps_the_returned_eye_above_the_ground() {
            let mut sim = SimulationController::new(Vec3::ZERO);
            sim.set_camera_mode(CameraMode::Isometric);
            sim.look_at(Vec3::new(0.0, 0.0, 0.0));

            let cam_pos = sim
                .apply_input(1.0 / 60.0, |x, _| Some(if x < 5.0 { 0.0 } else { 30.0 }))
                .eye;

            assert!(
                cam_pos.y >= 30.0 + crate::controller::CAMERA_CLEARANCE - EPS,
                "eye {cam_pos:?}"
            );
        }
    }

    mod pose {
        use super::*;

        #[test]
        fn set_position_yaw_pitch_when_called_is_reflected_by_getters() {
            let mut sim = SimulationController::new(Vec3::ZERO);

            sim.set_position_yaw_pitch(Vec3::new(3.0, 4.0, 5.0), 0.7, 0.3);

            assert_eq!(sim.position(), Vec3::new(3.0, 4.0, 5.0));
            assert_eq!(sim.yaw_pitch(), (0.7, 0.3));
        }

        #[test]
        fn look_at_when_first_person_turns_yaw_and_pitch_toward_target() {
            let mut sim = SimulationController::new(Vec3::ZERO);

            sim.look_at(Vec3::new(1.0, 1.0, 1.0));

            let (yaw, pitch) = sim.yaw_pitch();
            assert!((yaw - std::f32::consts::FRAC_PI_4).abs() < EPS);
            assert!((pitch - (1.0_f32 / 3.0_f32.sqrt()).asin()).abs() < EPS);
        }

        #[test]
        fn look_at_when_isometric_sets_rts_look_target() {
            let mut sim = SimulationController::new(Vec3::ZERO);
            sim.set_camera_mode(CameraMode::Isometric);
            assert_eq!(sim.camera_mode(), CameraMode::Isometric);

            sim.look_at(Vec3::new(7.0, 0.0, -3.0));

            assert_eq!(
                sim.player_controller.rts_look_target,
                Vec3::new(7.0, 0.0, -3.0)
            );
            assert_eq!(sim.yaw_pitch(), (0.0, 0.0));
        }
    }
}

/// Dynamic light management system for point lights
/// Handles light registration, updates, frustum culling, and GPU buffer management
use glam::{Mat4, Vec3, Vec4};

use crate::gpu_types::{DynamicLightsGpu, MAX_DYNAMIC_LIGHTS, PointLightGpu};

/// CPU-side light representation with full parameters
#[derive(Debug, Clone)]
pub struct Light {
    /// Unique identifier for this light
    pub id: u32,
    /// World position
    pub position: Vec3,
    /// Light color (RGB)
    pub color: Vec3,
    /// Light intensity multiplier
    pub intensity: f32,
    /// Maximum range (distance attenuation)
    pub range: f32,
    /// Whether this light is currently active
    pub enabled: bool,
}

impl Light {
    /// Create a new point light
    pub fn new_point(position: Vec3, color: Vec3, intensity: f32, range: f32) -> Self {
        static NEXT_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

        Self {
            id,
            position,
            color,
            intensity,
            range,
            enabled: true,
        }
    }

    /// Convert to GPU representation
    fn to_gpu(&self) -> PointLightGpu {
        PointLightGpu {
            position_range: [
                self.position.x,
                self.position.y,
                self.position.z,
                self.range,
            ],
            color_intensity: [self.color.x, self.color.y, self.color.z, self.intensity],
        }
    }

    /// Check if the light's bounding sphere intersects the camera frustum.
    ///
    /// Uses Gribb-Hartmann frustum plane extraction: if the sphere is
    /// entirely behind any of the 6 frustum planes, the light is culled.
    pub fn is_in_frustum(&self, view_proj: &Mat4) -> bool {
        let planes = extract_frustum_planes(view_proj);
        let pos = Vec4::new(self.position.x, self.position.y, self.position.z, 1.0);

        for plane in &planes {
            // Signed distance from light center to plane
            let dist = plane.dot(pos);
            if dist < -self.range {
                return false; // Entirely outside this half-space
            }
        }
        true
    }
}

/// Light manager handles collections of dynamic lights
#[derive(Debug)]
pub struct LightManager {
    /// All registered lights
    lights: Vec<Light>,
    /// Culled lights (visible this frame)
    culled_lights: Vec<usize>,
    /// GPU buffer data
    gpu_data: DynamicLightsGpu,
    /// Whether GPU data needs updating
    dirty: bool,
}

impl LightManager {
    /// Create a new light manager
    pub fn new() -> Self {
        Self {
            lights: Vec::new(),
            culled_lights: Vec::new(),
            gpu_data: DynamicLightsGpu::default(),
            dirty: true,
        }
    }

    /// Add a new light and return its ID
    pub fn add_light(&mut self, light: Light) -> u32 {
        let id = light.id;
        self.lights.push(light);
        self.dirty = true;
        id
    }

    /// Remove a light by ID
    pub fn remove_light(&mut self, id: u32) -> bool {
        if let Some(pos) = self.lights.iter().position(|l| l.id == id) {
            self.lights.remove(pos);
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// Get a mutable reference to a light by ID
    pub fn get_light_mut(&mut self, id: u32) -> Option<&mut Light> {
        self.dirty = true; // Assume mutation will occur
        self.lights.iter_mut().find(|l| l.id == id)
    }

    /// Update light position
    pub fn set_light_position(&mut self, id: u32, position: Vec3) {
        if let Some(light) = self.get_light_mut(id) {
            light.position = position;
        }
    }

    /// Enable or disable a light
    pub fn set_light_enabled(&mut self, id: u32, enabled: bool) {
        if let Some(light) = self.get_light_mut(id) {
            light.enabled = enabled;
        }
    }

    /// Perform frustum culling on all lights
    /// Updates internal culled_lights list with the indices of lights visible in any of
    /// `view_projs` (the main camera's, then each planar pass's).
    pub fn cull_lights(&mut self, view_projs: &[Mat4]) {
        self.culled_lights.clear();

        for (idx, light) in self.lights.iter().enumerate() {
            if !light.enabled {
                continue;
            }

            if view_projs
                .iter()
                .any(|view_proj| light.is_in_frustum(view_proj))
            {
                self.culled_lights.push(idx);
            }
        }

        self.dirty = true;
    }

    /// Update GPU buffer with culled lights
    /// Should be called after frustum culling
    pub fn update_gpu_data(&mut self) {
        if !self.dirty {
            return;
        }

        // Limit to MAX_DYNAMIC_LIGHTS
        let num_lights = self.culled_lights.len().min(MAX_DYNAMIC_LIGHTS);

        // Update light count
        self.gpu_data.light_count[0] = num_lights as u32;

        // Copy culled lights to GPU buffer
        for (dst_idx, &src_idx) in self.culled_lights.iter().take(num_lights).enumerate() {
            self.gpu_data.lights[dst_idx] = self.lights[src_idx].to_gpu();
        }

        // Zero out remaining slots (not strictly necessary but good practice)
        for dst_idx in num_lights..MAX_DYNAMIC_LIGHTS {
            self.gpu_data.lights[dst_idx] = PointLightGpu::default();
        }

        self.dirty = false;
    }

    /// Get GPU data for uploading to buffer
    pub fn gpu_data(&self) -> &DynamicLightsGpu {
        &self.gpu_data
    }

    /// Get all registered lights (regardless of culling state).
    pub fn all_lights(&self) -> &[Light] {
        &self.lights
    }
}

impl Default for LightManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Extract the 6 frustum planes from a view-projection matrix (Gribb-Hartmann method).
///
/// Each returned `Vec4` encodes a plane `(A, B, C, D)` such that
/// `Ax + By + Cz + D >= 0` for points inside the frustum.
/// The planes are normalized so that `(A,B,C).length() == 1`,
/// making `plane.dot(point)` the signed distance from the plane.
pub(crate) fn extract_frustum_planes(vp: &Mat4) -> [Vec4; 6] {
    let row = |i: usize| Vec4::new(vp.col(0)[i], vp.col(1)[i], vp.col(2)[i], vp.col(3)[i]);

    let r0 = row(0);
    let r1 = row(1);
    let r2 = row(2);
    let r3 = row(3);

    let mut planes = [
        r3 + r0, // Left
        r3 - r0, // Right
        r3 + r1, // Bottom
        r3 - r1, // Top
        r3 + r2, // Near  (wgpu uses depth [0,1] but adding works for both)
        r3 - r2, // Far
    ];

    for p in &mut planes {
        let len = Vec3::new(p.x, p.y, p.z).length();
        if len > 1e-8 {
            *p /= len;
        }
    }

    planes
}

#[cfg(test)]
mod tests {
    use glam::camera::rh::view::look_at_mat4;
    use moho_render_api::Lens;

    use super::*;

    fn light_at(position: Vec3, range: f32) -> Light {
        Light::new_point(position, Vec3::ONE, 1.0, range)
    }

    fn kept_positions(manager: &mut LightManager, view_projs: &[Mat4]) -> Vec<[f32; 3]> {
        manager.cull_lights(view_projs);
        manager.update_gpu_data();
        let gpu = manager.gpu_data();
        gpu.lights[..gpu.light_count[0] as usize]
            .iter()
            .map(|l| {
                [
                    l.position_range[0],
                    l.position_range[1],
                    l.position_range[2],
                ]
            })
            .collect()
    }

    #[test]
    fn a_light_outside_the_main_frustum_but_inside_a_planar_one_is_kept() {
        let lens = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        };
        let proj = lens.projection(16.0 / 9.0);
        // The camera at the origin looks down -z at a mirror 10 m ahead; the mirrored camera
        // stands 20 m ahead of it and looks back along +z.
        let main = proj * look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let planar = proj * look_at_mat4(Vec3::new(0.0, 0.0, -20.0), Vec3::ZERO, Vec3::Y);
        let mut manager = LightManager::new();
        manager.add_light(light_at(Vec3::new(0.0, 0.0, -30.0), 1.0));
        manager.add_light(light_at(Vec3::new(0.0, 0.0, 5.0), 1.0));
        manager.add_light(light_at(Vec3::new(1000.0, 0.0, 0.0), 1.0));

        let main_only = kept_positions(&mut manager, &[main]);
        let with_planar = kept_positions(&mut manager, &[main, planar]);

        assert_eq!(
            main_only,
            vec![[0.0, 0.0, -30.0]],
            "the lamp behind the camera is not in the main view"
        );
        assert_eq!(
            with_planar,
            vec![[0.0, 0.0, -30.0], [0.0, 0.0, 5.0]],
            "the lamp behind the camera lights the reflection; the far-off one lights nothing"
        );
    }

    #[test]
    fn no_view_projections_keep_no_lights() {
        let proj = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        }
        .projection(16.0 / 9.0);
        let main = proj * look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let mut manager = LightManager::new();
        manager.add_light(light_at(Vec3::new(0.0, 0.0, -10.0), 1.0));

        let with_main = kept_positions(&mut manager, &[main]);
        let with_none = kept_positions(&mut manager, &[]);

        assert_eq!(with_main, vec![[0.0, 0.0, -10.0]]);
        assert!(with_none.is_empty(), "{with_none:?}");
    }

    #[test]
    fn a_light_seen_only_by_the_second_of_three_views_is_kept_once() {
        let proj = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        }
        .projection(16.0 / 9.0);
        let away = proj * look_at_mat4(Vec3::ZERO, Vec3::Z, Vec3::Y);
        let toward = proj * look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let mut manager = LightManager::new();
        manager.add_light(light_at(Vec3::new(0.0, 0.0, -10.0), 1.0));

        let kept = kept_positions(&mut manager, &[away, toward, away]);

        assert_eq!(kept, vec![[0.0, 0.0, -10.0]]);
    }

    #[test]
    fn a_light_seen_by_several_views_is_kept_once() {
        let proj = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        }
        .projection(16.0 / 9.0);
        let toward = proj * look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let mut manager = LightManager::new();
        manager.add_light(light_at(Vec3::new(0.0, 0.0, -10.0), 1.0));

        let kept = kept_positions(&mut manager, &[toward, toward, toward]);

        assert_eq!(kept.len(), 1, "{kept:?}");
    }

    #[test]
    fn a_disabled_light_stays_out_whichever_frustum_sees_it() {
        let proj = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        }
        .projection(16.0 / 9.0);
        let main = proj * look_at_mat4(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let planar = proj * look_at_mat4(Vec3::new(0.0, 0.0, -20.0), Vec3::ZERO, Vec3::Y);
        let mut manager = LightManager::new();
        let id = manager.add_light(light_at(Vec3::new(0.0, 0.0, 5.0), 1.0));
        manager.set_light_enabled(id, false);

        let kept = kept_positions(&mut manager, &[main, planar]);

        assert!(kept.is_empty(), "{kept:?}");
    }

    #[test]
    fn an_infinite_reversed_frustum_culls_behind_and_beside_but_not_far() {
        let lens = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        };
        let view_proj = lens.projection(16.0 / 9.0);
        let visible =
            |position: Vec3, range: f32| light_at(position, range).is_in_frustum(&view_proj);

        assert!(visible(Vec3::new(0.0, 0.0, -50.0), 1.0), "ahead");
        assert!(
            visible(Vec3::new(0.0, 0.0, -1.0e6), 1.0),
            "a million metres ahead"
        );
        assert!(
            visible(Vec3::new(0.0, 0.0, 10.0), 100.0),
            "behind but its range reaches in"
        );
        assert!(!visible(Vec3::new(0.0, 0.0, 50.0), 1.0), "behind");
        assert!(!visible(Vec3::new(1000.0, 0.0, -10.0), 1.0), "beside");
        assert!(
            !visible(Vec3::new(0.0, 0.0, -0.01), 0.001),
            "nearer than the near plane"
        );
    }
}

//! Sun and moon shadow layers and uniform block as plain functions over glam types, so they run
//! without a GPU.

use glam::Vec3;

use super::cascades::CascadeFit;
use super::tier::ShadowTier;
use super::{
    ActiveShadowLight, CASCADE_BLEND, CASCADE_LAYERS, MIN_SHADOW_LIGHT_INTENSITY, MOON_CASCADES,
    SUN_CASCADES,
};
use crate::gpu_types::ShadowGpu;

/// Above this `|light_dir · Y|` the look-at's `forward × up` is too close to zero to normalise.
const OVERHEAD_DOT: f32 = 0.999;

/// The look-at up vector for a light toward `light_dir`. A light parallel to Y makes
/// `forward × up` zero, which normalises to NaN, so an overhead light looks along Z instead.
pub(super) fn light_up(light_dir: Vec3) -> Vec3 {
    if light_dir.dot(Vec3::Y).abs() > OVERHEAD_DOT {
        Vec3::Z
    } else {
        Vec3::Y
    }
}

/// The lights that cast a shadow this frame: sun in slot 0, moon in slot 1, each only when its
/// intensity is above `MIN_SHADOW_LIGHT_INTENSITY`.
pub(super) fn active_shadow_lights(sun: f32, moon: f32) -> Vec<ActiveShadowLight> {
    [(0, sun), (1, moon)]
        .into_iter()
        .filter(|(_, intensity)| *intensity > MIN_SHADOW_LIGHT_INTENSITY)
        .map(|(light_index, intensity)| ActiveShadowLight {
            light_index,
            intensity,
        })
        .collect()
}

/// The shadow-map layers to render for `active`: a sun's four cascades, a moon's two.
pub(super) fn shadow_passes(active: &[ActiveShadowLight], tier: ShadowTier) -> Vec<u32> {
    let lights = if tier.casts_shadows() { active } else { &[] };
    lights
        .iter()
        .flat_map(|light| match light.light_index {
            0 => 0..SUN_CASCADES as u32,
            _ => SUN_CASCADES as u32..CASCADE_LAYERS as u32,
        })
        .collect()
}

/// The shader's cascaded shadow block. `splits` are the sun's and the moon's far ends by view
/// depth; the effective shadow distance is the sun's last.
pub(super) fn shadow_gpu(
    sun: &[CascadeFit; SUN_CASCADES],
    moon: &[CascadeFit; MOON_CASCADES],
    splits: ([f32; SUN_CASCADES], [f32; MOON_CASCADES]),
    camera_forward: Vec3,
    (sun_intensity, moon_intensity): (f32, f32),
    tier: ShadowTier,
    angular_radius: f32,
) -> ShadowGpu {
    let mut matrices = [[[0.0; 4]; 4]; CASCADE_LAYERS];
    for (matrix, fit) in matrices.iter_mut().zip(sun.iter().chain(moon)) {
        *matrix = fit.view_proj.to_cols_array_2d();
    }
    let mut split_far = [[0.0; 4]; 2];
    split_far[0] = splits.0;
    split_far[1][..MOON_CASCADES].copy_from_slice(&splits.1);
    let pack = |field: fn(&CascadeFit) -> f32| {
        let mut packed = [[0.0; 4]; 2];
        for (slot, fit) in packed[0].iter_mut().zip(sun) {
            *slot = field(fit);
        }
        for (slot, fit) in packed[1].iter_mut().zip(moon) {
            *slot = field(fit);
        }
        packed
    };
    let texel_world = pack(|fit| fit.texel_world);
    let depth_range = pack(|fit| fit.depth_range);

    let block = ShadowGpu {
        matrices,
        split_far,
        texel_world,
        camera_forward: [
            camera_forward.x,
            camera_forward.y,
            camera_forward.z,
            CASCADE_BLEND,
        ],
        light_intensities: [sun_intensity, moon_intensity, 0.0, 0.0],
        metadata: [splits.0[SUN_CASCADES - 1], angular_radius.tan(), 0.0, 0.0],
        depth_range,
        pcss: [0.0; 4],
    };
    retier(block, tier)
}

/// `block` with the depth of the main camera's eye along its forward axis, the origin the
/// cascade splits are measured from. The shader subtracts it from a fragment's depth along
/// `camera_forward`, so a planar pass, whose camera uniform holds the reflected eye, still
/// picks cascades by the main camera's view depth.
pub(super) fn with_main_eye(mut block: ShadowGpu, eye: Vec3, camera_forward: Vec3) -> ShadowGpu {
    block.light_intensities[2] = eye.dot(camera_forward);
    block
}

/// `block` with `tier`'s filter radius, and its shadow distance zeroed when the tier is Off, so a
/// block kept across frames follows a tier change.
pub(super) fn retier(mut block: ShadowGpu, tier: ShadowTier) -> ShadowGpu {
    if !tier.casts_shadows() {
        block.metadata[0] = 0.0;
    }
    block.metadata[2] = tier.pcf_radius() as f32;
    block.pcss = tier.pcss_params().map_or([0.0; 4], |p| {
        [
            p.blocker_taps as f32,
            p.filter_taps as f32,
            p.max_radius_texels as f32,
            0.0,
        ]
    });
    block
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;
    use crate::shadow::{CASCADE_BLEND, DEFAULT_LIGHT_ANGULAR_RADIUS, MIN_SHADOW_LIGHT_INTENSITY};

    #[test]
    fn only_lights_above_the_floor_are_active() {
        let floor = MIN_SHADOW_LIGHT_INTENSITY;
        let cases: [(f32, f32, &[u32]); 5] = [
            (1.0, 0.5, &[0, 1]),
            (1.0, 0.0, &[0]),
            (0.0, 0.5, &[1]),
            (0.0, 0.0, &[]),
            (floor, floor, &[]),
        ];

        for (sun, moon, expected) in cases {
            let lights = active_shadow_lights(sun, moon);

            let slots: Vec<u32> = lights.iter().map(|l| l.light_index).collect();
            assert_eq!(slots, expected, "sun {sun}, moon {moon}");
        }
    }

    #[test]
    fn active_lights_carry_slot_and_intensity() {
        let lights = active_shadow_lights(0.8, 0.4);

        assert_eq!(lights[0].light_index, 0);
        assert_eq!(lights[0].intensity, 0.8);
        assert_eq!(lights[1].light_index, 1);
        assert_eq!(lights[1].intensity, 0.4);
    }

    fn light(light_index: u32) -> ActiveShadowLight {
        ActiveShadowLight {
            light_index,
            intensity: 1.0,
        }
    }

    #[test]
    fn passes_are_the_active_lights_cascade_layers() {
        let cases: [(&[ActiveShadowLight], &[u32]); 4] = [
            (&[light(0)], &[0, 1, 2, 3]),
            (&[light(1)], &[4, 5]),
            (&[light(0), light(1)], &[0, 1, 2, 3, 4, 5]),
            (&[], &[]),
        ];

        for (active, expected) in cases {
            let layers = shadow_passes(active, ShadowTier::High);

            assert_eq!(layers, expected, "active {active:?}");
        }
    }

    fn fits() -> ([CascadeFit; SUN_CASCADES], [CascadeFit; MOON_CASCADES]) {
        let fit = |i: u32| CascadeFit {
            view_proj: Mat4::from_translation(Vec3::new(i as f32, 2.0 * i as f32, 3.0)),
            texel_world: 0.01 * (i + 1) as f32,
            depth_range: 100.0 * (i + 1) as f32,
        };
        (
            std::array::from_fn(|i| fit(i as u32)),
            std::array::from_fn(|i| fit(4 + i as u32)),
        )
    }

    #[test]
    fn off_lists_no_passes_and_zero_distance() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        let layers = shadow_passes(&[light(0), light(1)], ShadowTier::Off);
        let gpu = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::new(0.0, 0.6, -0.8),
            (0.9, 0.3),
            ShadowTier::Off,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        );

        assert!(layers.is_empty(), "layers {layers:?}");
        assert_eq!(gpu.metadata[0], 0.0);
    }

    #[test]
    fn a_kept_block_takes_the_new_tiers_radius_and_off_switch() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);
        let mut kept = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::NEG_Z,
            (0.9, 0.3),
            ShadowTier::High,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        );
        kept.metadata[3] = 42.0;

        let off = retier(kept, ShadowTier::Off);
        let low = retier(kept, ShadowTier::Low);

        let tangent = DEFAULT_LIGHT_ANGULAR_RADIUS.tan();
        assert_eq!(
            off.metadata,
            [0.0, tangent, 0.0, 42.0],
            "Off disables the kept block"
        );
        assert_eq!(
            low.metadata,
            [700.0, tangent, 1.0, 42.0],
            "Low keeps the distance"
        );
        assert_eq!(off.matrices, kept.matrices);
        assert_eq!(low.pcss, [0.0; 4], "Low drops the kept High block's search");
        assert_eq!(
            retier(low, ShadowTier::Ultra).pcss,
            [24.0, 48.0, 7.0, 0.0],
            "Ultra refills the search"
        );
    }

    #[test]
    fn gpu_block_carries_the_filter_radius_in_metadata_z() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        for (tier, radius) in [
            (ShadowTier::Low, 1.0),
            (ShadowTier::Medium, 1.0),
            (ShadowTier::High, 2.0),
            (ShadowTier::Ultra, 3.0),
        ] {
            let gpu = shadow_gpu(
                &sun,
                &moon,
                splits,
                Vec3::NEG_Z,
                (0.9, 0.3),
                tier,
                DEFAULT_LIGHT_ANGULAR_RADIUS,
            );

            assert_eq!(gpu.metadata[2], radius, "{tier:?}");
            assert_eq!(gpu.metadata[0], 700.0, "{tier:?}: distance stays on");
        }
    }

    #[test]
    fn gpu_block_carries_pcss_taps_per_tier() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);
        let expected = [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
            [16.0, 32.0, 6.0, 0.0],
            [24.0, 48.0, 7.0, 0.0],
        ];

        for (level, pcss) in expected.into_iter().enumerate() {
            let tier = ShadowTier::from_level(level as u8);

            let gpu = shadow_gpu(
                &sun,
                &moon,
                splits,
                Vec3::NEG_Z,
                (0.9, 0.3),
                tier,
                DEFAULT_LIGHT_ANGULAR_RADIUS,
            );

            assert_eq!(gpu.pcss, pcss, "level {level}");
        }
    }

    #[test]
    fn low_and_medium_blocks_differ_from_high_only_in_the_filter_fields() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);
        let build = |tier| {
            shadow_gpu(
                &sun,
                &moon,
                splits,
                Vec3::NEG_Z,
                (0.9, 0.3),
                tier,
                DEFAULT_LIGHT_ANGULAR_RADIUS,
            )
        };
        let high = build(ShadowTier::High);

        for tier in [ShadowTier::Low, ShadowTier::Medium] {
            let gpu = build(tier);

            assert_eq!(gpu.matrices, high.matrices, "{tier:?}");
            assert_eq!(gpu.split_far, high.split_far, "{tier:?}");
            assert_eq!(gpu.texel_world, high.texel_world, "{tier:?}");
            assert_eq!(gpu.depth_range, high.depth_range, "{tier:?}");
            assert_eq!(gpu.camera_forward, high.camera_forward, "{tier:?}");
            assert_eq!(gpu.light_intensities, high.light_intensities, "{tier:?}");
            assert_eq!(gpu.metadata[0], high.metadata[0], "{tier:?}");
            assert_eq!(gpu.metadata[1], high.metadata[1], "{tier:?}");
            assert_eq!(gpu.metadata[3], high.metadata[3], "{tier:?}");
            assert_eq!(gpu.metadata[2], 1.0, "{tier:?}: fixed filter radius");
            assert_eq!(gpu.pcss, [0.0; 4], "{tier:?}: no blocker search");
        }
    }

    #[test]
    fn gpu_block_carries_the_light_angular_tangent() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        let gpu = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::NEG_Z,
            (0.9, 0.3),
            ShadowTier::High,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        );

        assert_eq!(DEFAULT_LIGHT_ANGULAR_RADIUS, 0.02);
        assert_eq!(gpu.metadata[1], 0.02f32.tan());
    }

    #[test]
    fn the_block_carries_the_tangent_of_the_given_angular_radius() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        let gpu = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::NEG_Z,
            (0.9, 0.3),
            ShadowTier::High,
            0.05,
        );

        assert_eq!(gpu.metadata[1], 0.05_f32.tan());
    }

    #[test]
    fn gpu_block_packs_depth_ranges_for_both_lights() {
        let (sun, moon) = fits();
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        let gpu = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::NEG_Z,
            (0.9, 0.3),
            ShadowTier::High,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        );

        assert_eq!(
            gpu.depth_range,
            [
                [
                    sun[0].depth_range,
                    sun[1].depth_range,
                    sun[2].depth_range,
                    sun[3].depth_range
                ],
                [moon[0].depth_range, moon[1].depth_range, 0.0, 0.0]
            ]
        );
    }

    #[test]
    fn gpu_block_packs_six_layers_splits_and_texel_sizes() {
        let fit = |i: u32| CascadeFit {
            view_proj: Mat4::from_translation(Vec3::new(i as f32, 2.0 * i as f32, 3.0)),
            texel_world: 0.01 * (i + 1) as f32,
            depth_range: 100.0 * (i + 1) as f32,
        };
        let sun: [CascadeFit; SUN_CASCADES] = std::array::from_fn(|i| fit(i as u32));
        let moon: [CascadeFit; MOON_CASCADES] = std::array::from_fn(|i| fit(4 + i as u32));
        let splits = ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]);

        let gpu = shadow_gpu(
            &sun,
            &moon,
            splits,
            Vec3::new(0.0, 0.6, -0.8),
            (0.9, 0.3),
            ShadowTier::High,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        );

        for (layer, fit) in sun.iter().chain(&moon).enumerate() {
            assert_eq!(
                gpu.matrices[layer],
                fit.view_proj.to_cols_array_2d(),
                "layer {layer}"
            );
        }
        assert_eq!(
            gpu.split_far,
            [[30.0, 90.0, 300.0, 700.0], [50.0, 700.0, 0.0, 0.0]]
        );
        assert_eq!(
            gpu.texel_world,
            [
                [
                    sun[0].texel_world,
                    sun[1].texel_world,
                    sun[2].texel_world,
                    sun[3].texel_world
                ],
                [moon[0].texel_world, moon[1].texel_world, 0.0, 0.0]
            ]
        );
        assert_eq!(gpu.camera_forward, [0.0, 0.6, -0.8, CASCADE_BLEND]);
        assert_eq!(gpu.light_intensities, [0.9, 0.3, 0.0, 0.0]);
        assert_eq!(
            gpu.metadata,
            [700.0, DEFAULT_LIGHT_ANGULAR_RADIUS.tan(), 2.0, 0.0],
            "the effective shadow distance is the sun's last split"
        );
    }

    /// What `fragment.wgsl` computes for the cascade depth of a fragment.
    fn shader_view_depth(block: &ShadowGpu, world_pos: Vec3) -> f32 {
        let forward = Vec3::from_slice(&block.camera_forward[..3]);
        world_pos.dot(forward) - block.light_intensities[2]
    }

    fn block_for(forward: Vec3) -> ShadowGpu {
        let (sun, moon) = fits();
        shadow_gpu(
            &sun,
            &moon,
            ([30.0, 90.0, 300.0, 700.0], [50.0, 700.0]),
            forward,
            (0.9, 0.3),
            ShadowTier::High,
            DEFAULT_LIGHT_ANGULAR_RADIUS,
        )
    }

    #[test]
    fn reflected_fragment_depth_is_measured_from_the_main_eye() {
        let forward = Vec3::Z;
        let eye = Vec3::new(0.0, 1.6, -4.0);
        let block = with_main_eye(block_for(forward), eye, forward);

        let depth = shader_view_depth(&block, Vec3::new(0.0, 1.0, 6.0));

        assert!((depth - 10.0).abs() < 1e-5, "depth {depth}");
    }

    #[test]
    fn a_planar_pass_with_a_mirrored_eye_still_gets_the_main_view_depth() {
        use moho_render_api::{ReflectiveKind, ReflectivePlane};

        let forward = Vec3::Z;
        let eye = Vec3::new(0.0, 1.6, -4.0);
        let mirror = ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(0.0, 2.0, 10.0),
            Vec3::NEG_Z,
            Vec3::Y,
            [2.0, 1.5],
        )
        .expect("a valid mirror");
        let reflected_eye = crate::planar::math::reflection(&mirror).transform_point3(eye);
        let block = with_main_eye(block_for(forward), eye, forward);
        let point = Vec3::new(0.0, 1.0, 6.0);

        let depth = shader_view_depth(&block, point);

        assert!((depth - 10.0).abs() < 1e-4, "main depth {depth}");
        let from_reflected_eye = (point - reflected_eye).dot(forward);
        assert!(
            (depth - from_reflected_eye).abs() > 1.0,
            "measuring from the reflected eye ({from_reflected_eye}) would pick other cascades"
        );
    }

    #[test]
    fn main_eye_offset_follows_an_oblique_eye_and_forward() {
        let forward = Vec3::new(0.0, 0.6, -0.8);
        let eye = Vec3::new(10.0, 20.0, -5.0);
        let block = with_main_eye(block_for(forward), eye, forward);

        let depth = shader_view_depth(&block, eye + forward * 42.0);

        assert!((depth - 42.0).abs() < 1e-4, "depth {depth}");
    }

    #[test]
    fn main_eye_leaves_the_light_intensities_and_other_fields_alone() {
        let forward = Vec3::Z;
        let plain = block_for(forward);

        let block = with_main_eye(plain, Vec3::new(1.0, 2.0, 3.0), forward);

        assert_eq!(block.light_intensities[0], 0.9);
        assert_eq!(block.light_intensities[1], 0.3);
        assert_eq!(block.light_intensities[3], 0.0);
        assert_eq!(block.camera_forward, plain.camera_forward);
        assert_eq!(block.split_far, plain.split_far);
        assert_eq!(block.metadata, plain.metadata);
    }
}

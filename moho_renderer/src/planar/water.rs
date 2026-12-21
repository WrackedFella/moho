//! Water surfaces: which planes draw as water this frame, what each one's uniform carries
//! and whether the scene copy they read is needed.

use crate::gpu_types::WaterSurfaceGpu;
use glam::{Mat4, Vec3};
use moho_render_api::{ReflectivePlane, WaterLook};

/// One water plane to draw this frame and where its reflection comes from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct WaterDraw {
    /// Index into the frame's planes.
    pub plane: usize,
    /// The planar pass slot that shows this plane's reflection; `None` draws the sky.
    pub slot: Option<usize>,
}

/// The water planes to draw, in plane order: every water plane the camera is in front of
/// and that is not wholly outside the view, whatever the mirror quality. `planar` is the
/// plane indices that got a planar pass, in slot order.
pub(crate) fn water_draws(
    planes: &[ReflectivePlane],
    eye: Vec3,
    view_proj: Mat4,
    planar: &[usize],
) -> Vec<WaterDraw> {
    let _ = (planes, eye, view_proj, planar);
    Vec::new()
}

/// Whether the HDR colour and depth copies the water pass reads must be made this frame.
pub(crate) fn needs_scene_copy(draws: &[WaterDraw]) -> bool {
    let _ = draws;
    true
}

/// The uniform the water shader reads for `plane` drawn with `look` at ripple `clock`
/// seconds, reflecting planar slot `slot` or the sky when `None`.
pub(crate) fn surface_uniform(
    plane: &ReflectivePlane,
    look: &WaterLook,
    clock: f32,
    slot: Option<usize>,
) -> WaterSurfaceGpu {
    let _ = (plane, look, clock, slot);
    bytemuck::Zeroable::zeroed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planar::MirrorQuality;
    use crate::planar::select::select_planes;
    use glam::camera::rh::view::look_at_mat4;
    use moho_render_api::{Lens, ReflectiveKind};

    const EYE: Vec3 = Vec3::new(0.0, 1.7, 0.0);

    fn view_proj() -> Mat4 {
        let lens = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        };
        lens.projection(16.0 / 9.0) * look_at_mat4(EYE, EYE + Vec3::NEG_Z, Vec3::Y)
    }

    /// A flat pool surface at height `y`, centred `distance` metres ahead of the eye
    /// (negative: behind it), facing up.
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

    fn mirror_ahead(distance: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(0.0, 1.7, -distance),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane")
    }

    fn draws(planes: &[ReflectivePlane], quality: MirrorQuality) -> Vec<WaterDraw> {
        let planar = select_planes(planes, EYE, view_proj(), quality);
        water_draws(planes, EYE, view_proj(), &planar)
    }

    #[test]
    fn visible_water_is_drawn_at_mirrors_off_with_the_sky_source() {
        let planes = [pool(0.9, 8.0)];

        let drawn = draws(&planes, MirrorQuality::Off);

        assert_eq!(
            drawn,
            vec![WaterDraw {
                plane: 0,
                slot: None
            }],
            "no planar pass, the water still draws"
        );
        let ReflectiveKind::Water(look) = planes[0].kind() else {
            panic!("a water plane");
        };
        let uniform = surface_uniform(&planes[0], &look, 0.0, drawn[0].slot);
        assert_eq!(uniform.normal_slot[3], -1.0, "slot index -1 means the sky");
    }

    #[test]
    fn visible_water_with_a_planar_pass_draws_from_its_slot() {
        let planes = [pool(0.9, 8.0), pool(0.9, 14.0)];

        let drawn = draws(&planes, MirrorQuality::Full);

        assert_eq!(
            drawn,
            vec![
                WaterDraw {
                    plane: 0,
                    slot: Some(0)
                },
                WaterDraw {
                    plane: 1,
                    slot: Some(1)
                },
            ]
        );
    }

    #[test]
    fn water_past_the_planar_cap_still_draws_from_the_sky() {
        let planes = [pool(0.9, 30.0), pool(0.9, 8.0), mirror_ahead(12.0)];

        let drawn = draws(&planes, MirrorQuality::Full);

        assert_eq!(
            drawn,
            vec![
                WaterDraw {
                    plane: 0,
                    slot: None
                },
                WaterDraw {
                    plane: 1,
                    slot: Some(0)
                },
            ],
            "the mirror and the near water took the two passes; the far water has none; \
             the mirror is not water"
        );
    }

    #[test]
    fn water_behind_the_camera_is_not_drawn() {
        let planes = [pool(0.9, -8.0)];

        let off = draws(&planes, MirrorQuality::Off);
        let full = draws(&planes, MirrorQuality::Full);

        assert!(off.is_empty(), "{off:?}");
        assert!(full.is_empty(), "{full:?}");
    }

    #[test]
    fn water_seen_from_below_is_not_drawn() {
        let planes = [pool(3.0, 8.0)];

        let drawn = draws(&planes, MirrorQuality::Off);

        assert!(drawn.is_empty(), "no underwater view: {drawn:?}");
    }

    #[test]
    fn no_visible_water_skips_the_scene_copy() {
        let none = draws(&[], MirrorQuality::Full);
        let only_a_mirror = draws(&[mirror_ahead(10.0)], MirrorQuality::Full);
        let behind = draws(&[pool(0.9, -8.0)], MirrorQuality::Full);
        let visible = draws(&[pool(0.9, 8.0)], MirrorQuality::Off);

        assert!(!needs_scene_copy(&none));
        assert!(!needs_scene_copy(&only_a_mirror));
        assert!(!needs_scene_copy(&behind));
        assert!(
            needs_scene_copy(&visible),
            "visible water reads the copies, at Mirrors Off too"
        );
    }

    #[test]
    fn surface_uniform_packs_the_look_and_slot() {
        let mut look = WaterLook::default();
        look.shallow = [0.1, 0.2, 0.3];
        look.deep = [0.4, 0.5, 0.6];
        look.clarity = 2.5;
        look.shore_fade = 0.25;
        look.ripple_strength = 0.5;
        look.ripple_scale = 1.25;
        look.ripple_speed = 0.75;
        let plane = ReflectivePlane::new(
            ReflectiveKind::Water(look),
            Vec3::new(-11.0, 0.9, -15.0),
            Vec3::Y,
            Vec3::NEG_Z,
            [3.0, 2.0],
        )
        .expect("a valid pool");

        let planar = surface_uniform(&plane, &look, 12.5, Some(1));
        let sky = surface_uniform(&plane, &look, 12.5, None);

        assert_eq!(planar.origin_clock, [-11.0, 0.9, -15.0, 12.5]);
        assert_eq!(
            planar.right_half[..3],
            [3.0, 0.0, 0.0],
            "right times half u"
        );
        assert_eq!(planar.up_half[..3], [0.0, 0.0, -2.0], "up times half v");
        assert_eq!(planar.normal_slot, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(planar.shallow_clarity, [0.1, 0.2, 0.3, 2.5]);
        assert_eq!(planar.deep_shore, [0.4, 0.5, 0.6, 0.25]);
        assert_eq!(planar.ripple[..3], [0.5, 1.25, 0.75]);
        assert_eq!(sky.normal_slot, [0.0, 1.0, 0.0, -1.0]);
        assert_eq!(
            WaterSurfaceGpu {
                normal_slot: planar.normal_slot,
                ..sky
            },
            planar,
            "the slot is the only difference between the two uniforms"
        );
    }
}

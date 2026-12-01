//! The mirror surface pass: the reflective rectangle drawn over the main pass's colour.

use crate::gpu_types::PlaneSurfaceGpu;
use bytemuck::Zeroable;
use moho_render_api::ReflectivePlane;

/// What a mirror surface shows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceSource {
    /// The sky along the reflected view vector (quality Off).
    Sky,
    /// The slot's planar reflection texture.
    Planar,
}

/// The uniform the surface shader reads for `plane`: its origin, `right * half_u`,
/// `up * half_v`, and `params.x` set to 0 for [`SurfaceSource::Sky`], 1 for
/// [`SurfaceSource::Planar`].
pub(crate) fn surface_uniform(plane: &ReflectivePlane, source: SurfaceSource) -> PlaneSurfaceGpu {
    let flag = match source {
        SurfaceSource::Sky => 0.0,
        SurfaceSource::Planar => 1.0,
    };
    PlaneSurfaceGpu {
        origin: plane.origin.extend(0.0).to_array(),
        right_half: (plane.right() * plane.half_extents[0])
            .extend(0.0)
            .to_array(),
        up_half: (plane.up * plane.half_extents[1]).extend(0.0).to_array(),
        params: [flag, 0.0, 0.0, 0.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use moho_render_api::ReflectiveKind;

    fn plane() -> ReflectivePlane {
        ReflectivePlane {
            kind: ReflectiveKind::Mirror,
            origin: Vec3::new(3.5, 2.0, 11.74),
            normal: Vec3::NEG_Z,
            up: Vec3::Y,
            half_extents: [2.5, 1.5],
        }
    }

    #[test]
    fn surface_uniform_carries_the_source_flag() {
        let sky = surface_uniform(&plane(), SurfaceSource::Sky);
        let planar = surface_uniform(&plane(), SurfaceSource::Planar);

        assert_eq!(sky.params[0], 0.0);
        assert_eq!(planar.params[0], 1.0);
    }

    #[test]
    fn surface_uniform_carries_the_scaled_rectangle_axes() {
        let plane = plane();

        let gpu = surface_uniform(&plane, SurfaceSource::Planar);

        let xyz = |v: [f32; 4]| Vec3::new(v[0], v[1], v[2]);
        assert_eq!(xyz(gpu.origin), plane.origin);
        assert_eq!(
            xyz(gpu.right_half),
            plane.up.cross(plane.normal) * 2.5,
            "right times the first half extent"
        );
        assert_eq!(
            xyz(gpu.up_half),
            plane.up * 1.5,
            "up times the second half extent"
        );
    }
}

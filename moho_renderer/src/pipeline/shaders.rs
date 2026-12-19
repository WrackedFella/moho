//! Shader loading and compilation for the pipeline.
//!
//! This module handles loading and compiling shader modules:
//! - Main shader: common, sky, normal, vertex, shadow filter, reflection, octahedral and
//!   fragment sources concatenated
//! - Skybox shader: 2 WGSL files concatenated (sky, skybox)
//! - SSR trace and composite shaders: one file each, holding verbatim copies of the shared
//!   sources they need (the tests below keep the copies in step)

/// The main shader's WGSL, in the order the module doc lists.
pub fn main_shader_source() -> String {
    [
        include_str!("../../../shaders/common.wgsl"),
        include_str!("../../../shaders/sky.wgsl"),
        include_str!("../../../shaders/normal.wgsl"),
        include_str!("../../../shaders/vertex.wgsl"),
        include_str!("../../../shaders/shadow_filter.wgsl"),
        include_str!("../../../shaders/reflection.wgsl"),
        include_str!("../../../shaders/octahedral.wgsl"),
        include_str!("../../../shaders/fragment.wgsl"),
    ]
    .join("\n\n")
}

/// The skinning compute shader's WGSL: the shared normal helper and the skin source concatenated.
pub fn skin_shader_source() -> String {
    [
        include_str!("../../../shaders/normal.wgsl"),
        include_str!("../../../shaders/skin.wgsl"),
    ]
    .join("\n\n")
}

/// The skybox shader's WGSL: the shared sky gradient and the skybox sources concatenated.
pub fn skybox_shader_source() -> String {
    [
        include_str!("../../../shaders/sky.wgsl"),
        include_str!("../../../shaders/skybox.wgsl"),
    ]
    .join("\n\n")
}

/// The mirror surface shader's WGSL: the shared sky gradient and the mirror surface sources
/// concatenated.
pub fn mirror_surface_shader_source() -> String {
    [
        include_str!("../../../shaders/sky.wgsl"),
        include_str!("../../../shaders/mirror_surface.wgsl"),
    ]
    .join("\n\n")
}

/// WGSL source of the screen-space reflection trace pass.
pub fn ssr_trace_shader_source() -> &'static str {
    include_str!("../../../shaders/ssr_trace.wgsl")
}

/// WGSL source of the screen-space reflection composite pass.
pub fn ssr_composite_shader_source() -> &'static str {
    include_str!("../../../shaders/ssr_composite.wgsl")
}

/// WGSL source of the tone-map pass shader.
pub fn tonemap_shader_source() -> &'static str {
    include_str!("../../../shaders/tonemap.wgsl")
}

/// WGSL source of the bloom prefilter, downsample and upsample shader.
pub fn bloom_shader_source() -> &'static str {
    include_str!("../../../shaders/bloom.wgsl")
}

/// WGSL source of the auto-exposure luminance histogram compute shader.
pub fn luminance_histogram_shader_source() -> &'static str {
    include_str!("../../../shaders/luminance_histogram.wgsl")
}

/// WGSL source of the UI pass shader.
pub fn ui_shader_source() -> &'static str {
    include_str!("../../../shaders/ui.wgsl")
}

/// Load and compile all shader modules.
///
/// Returns `(main_shader, skybox_shader)`, built from [`main_shader_source`] and
/// [`skybox_shader_source`].
pub fn load_shaders(device: &wgpu::Device) -> (wgpu::ShaderModule, wgpu::ShaderModule) {
    let main_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("shader"),
        source: wgpu::ShaderSource::Wgsl(main_shader_source().into()),
    });
    let skybox_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("skybox-shader"),
        source: wgpu::ShaderSource::Wgsl(skybox_shader_source().into()),
    });

    (main_shader, skybox_shader)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKY: &str = include_str!("../../../shaders/sky.wgsl");
    const REFLECTION: &str = include_str!("../../../shaders/reflection.wgsl");
    const OCTAHEDRAL: &str = include_str!("../../../shaders/octahedral.wgsl");

    #[test]
    fn the_composite_computes_the_sky_term_the_main_pass_added() {
        let composite = ssr_composite_shader_source();

        for (name, shared) in [("sky.wgsl", SKY), ("reflection.wgsl", REFLECTION)] {
            assert!(
                composite.contains(shared.trim()),
                "ssr_composite.wgsl embeds {name} unchanged"
            );
        }
    }

    /// The byte size naga lays the struct `name` out with in `source`.
    fn struct_span(source: &str, name: &str) -> usize {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        let (_, ty) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("the shader declares {name}"));
        match &ty.inner {
            naga::TypeInner::Struct { span, .. } => *span as usize,
            other => panic!("{name} is {other:?}"),
        }
    }

    #[test]
    fn ssr_shader_structs_match_their_rust_uniforms() {
        let trace = ssr_trace_shader_source();
        let composite = ssr_composite_shader_source();

        let ssr_spans = [struct_span(trace, "Ssr"), struct_span(composite, "Ssr")];
        let lighting_span = struct_span(composite, "Lighting");

        let ssr_size = std::mem::size_of::<crate::gpu_types::SsrGpu>();
        assert_eq!(ssr_spans, [ssr_size, ssr_size]);
        assert_eq!(
            lighting_span,
            std::mem::size_of::<crate::gpu_types::LightingGpu>()
        );
    }

    #[test]
    fn both_ssr_passes_decode_the_normal_the_main_pass_encoded() {
        for (name, source) in [
            ("ssr_trace.wgsl", ssr_trace_shader_source()),
            ("ssr_composite.wgsl", ssr_composite_shader_source()),
        ] {
            assert!(
                source.contains(OCTAHEDRAL.trim()),
                "{name} embeds octahedral.wgsl unchanged"
            );
        }
        assert!(main_shader_source().contains(OCTAHEDRAL.trim()));
    }
}

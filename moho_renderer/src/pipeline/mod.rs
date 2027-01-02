//! Pipeline setup and configuration for the renderer.
//!
//! This module handles:
//! - Shader loading and compilation (main shader from 3 files, skybox shader from disk)
//! - Bind group layout creation (camera, shadow, lighting)
//! - Pipeline layout creation (main and skybox)
//! - Render pipeline creation (main with depth/blend, skybox without depth write)
//!
//! # Architecture
//!
//! The `PipelineSetup` struct encapsulates all pipeline-related resources needed
//! by the renderer. It's created during initialization and provides access to:
//! - Compiled shader modules
//! - Bind group layouts for camera, materials, and shadows
//! - Pipeline layouts for main rendering and skybox
//! - Render pipelines for main pass and skybox pass
//!
//! # Module Structure
//!
//! - `shaders`: Shader loading and compilation
//! - `layouts`: Bind group and pipeline layout creation
//! - `mod`: Pipeline orchestration and render pipeline creation
//!
//! Outside the crate only the shader sources and the two vertex-attribute tables are
//! public, for shader validation.

pub(crate) mod layouts;
mod marker;
mod shaders;

pub use shaders::{
    bloom_shader_source, luminance_histogram_shader_source, main_shader_source,
    mirror_surface_shader_source, skin_shader_source, skybox_shader_source,
    ssr_composite_shader_source, ssr_trace_shader_source, tonemap_shader_source, ui_shader_source,
    water_surface_shader_source,
};

use crate::types::{GpuInstance, Shading, Vertex};

/// Format of the main depth texture: 32-bit float, reversed (near at 1, infinity at 0).
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Value the main depth texture is cleared to each frame: the far value.
pub(crate) const DEPTH_CLEAR: f32 = 0.0;
/// Depth test of the main pass.
pub(crate) const DEPTH_COMPARE: wgpu::CompareFunction = wgpu::CompareFunction::Greater;
/// Depth test of the skybox and markers, which draw at the cleared depth.
pub(crate) const DEPTH_COMPARE_INCLUSIVE: wgpu::CompareFunction =
    wgpu::CompareFunction::GreaterEqual;

/// Per-vertex attributes of the main pipeline; order must match `types::Vertex`.
pub const MAIN_VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
    0 => Float32x3,
    1 => Float32x3,
    2 => Float32,
    3 => Uint32,
    10 => Float32, // 10+ to avoid the instance buffer's 4-9
    11 => Float32x3,
    12 => Float32,
    13 => Uint32,
    14 => Float32x2,
];

/// Per-instance attributes of the main pipeline; order must match `types::GpuInstance`.
pub const MAIN_INSTANCE_ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
    4 => Float32x4,
    5 => Float32x4,
    6 => Float32x4,
    7 => Float32x4,
    8 => Uint32,
    9 => Uint32,
];

/// The scene pass a main or skybox pipeline draws in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScenePass {
    /// The main pass: HDR colour plus the two surface attachments the SSR passes read.
    Main,
    /// A planar reflection pass: colour only, seen through a mirror.
    Planar,
}

impl ScenePass {
    /// A reflection flips winding, so the planar passes see front faces clockwise.
    fn front_face(self) -> wgpu::FrontFace {
        match self {
            Self::Main => wgpu::FrontFace::Ccw,
            Self::Planar => wgpu::FrontFace::Cw,
        }
    }

    /// The pass's colour targets: `colour`, then in the main pass the surface attachments,
    /// unblended and written through `surface_mask`.
    fn targets(
        self,
        colour: wgpu::ColorTargetState,
        surface_mask: wgpu::ColorWrites,
    ) -> Vec<Option<wgpu::ColorTargetState>> {
        let surface = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: surface_mask,
            })
        };
        match self {
            Self::Main => vec![
                Some(colour),
                surface(crate::ssr::SURFACE_A_FORMAT),
                surface(crate::ssr::SURFACE_B_FORMAT),
            ],
            Self::Planar => vec![Some(colour)],
        }
    }
}

/// Error type for pipeline initialization failures.
#[derive(Debug)]
pub(crate) enum PipelineInitError {
    /// Camera buffer size calculation failed
    CameraBuffer(String),
    /// Lighting buffer size calculation failed
    LightingBuffer(String),
    /// Shadow matrix buffer size calculation failed
    ShadowMatrix(String),
    /// CSM matrix buffer size calculation failed
    CsmMatrix(String),
}

impl std::fmt::Display for PipelineInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CameraBuffer(msg) => write!(f, "Camera buffer size error: {msg}"),
            Self::LightingBuffer(msg) => write!(f, "Lighting buffer size error: {msg}"),
            Self::ShadowMatrix(msg) => write!(f, "Shadow matrix size error: {msg}"),
            Self::CsmMatrix(msg) => write!(f, "CSM matrix size error: {msg}"),
        }
    }
}

impl std::error::Error for PipelineInitError {}

/// Encapsulates all pipeline-related resources for the renderer.
///
/// This struct holds compiled shaders, bind group layouts, pipeline layouts,
/// and render pipelines. It's created once during initialization and provides
/// immutable access to these resources throughout the renderer's lifetime.
pub(crate) struct PipelineSetup {
    // Shaders (kept for potential future use - hot reloading, debugging)
    #[allow(dead_code)]
    main_shader: wgpu::ShaderModule,
    #[allow(dead_code)]
    skybox_shader: wgpu::ShaderModule,

    // Bind group layouts
    camera_bgl: wgpu::BindGroupLayout,
    shadow_bgl: wgpu::BindGroupLayout,
    texture_bgl: wgpu::BindGroupLayout,
    surface_look_bgl: wgpu::BindGroupLayout,

    // Pipeline layouts (kept for potential future use - additional pipelines)
    #[allow(dead_code)]
    main_pipeline_layout: wgpu::PipelineLayout,
    #[allow(dead_code)]
    skybox_pipeline_layout: wgpu::PipelineLayout,

    // Render pipelines
    main_pipeline: wgpu::RenderPipeline,
    mirrored_main_pipeline: wgpu::RenderPipeline,
    surface_pipeline: wgpu::RenderPipeline,
    mirrored_surface_pipeline: wgpu::RenderPipeline,
    skybox_pipeline: wgpu::RenderPipeline,
    planar_skybox_pipeline: wgpu::RenderPipeline,
    marker_pipeline: wgpu::RenderPipeline,
    marker_outline_pipeline: wgpu::RenderPipeline,

    // Configuration
    depth_format: wgpu::TextureFormat,
}

impl PipelineSetup {
    /// Create a new pipeline setup with all shaders, layouts, and pipelines.
    ///
    /// This performs the complete pipeline initialization:
    /// 1. Load and compile shaders (main: 3 files concatenated, skybox: from disk)
    /// 2. Create bind group layouts (camera with 3 bindings, shadow with 3 bindings,
    ///    base-colour texture with 2 bindings)
    /// 3. Create pipeline layouts (main: 3 bind groups, skybox: 1 bind group)
    /// 4. Create render pipelines (main: with depth and blend, skybox: no depth write)
    ///
    /// # Arguments
    ///
    /// * `device` - The wgpu device to create resources on
    /// * `config` - The surface configuration (provides format)
    ///
    /// # Errors
    ///
    /// Returns `PipelineInitError` if:
    /// - Skybox shader file cannot be read
    /// - Buffer size calculations fail (should never happen with valid types)
    pub fn new(
        device: &wgpu::Device,
        config: &wgpu::SurfaceConfiguration,
    ) -> Result<Self, PipelineInitError> {
        // 1. Load and compile shaders
        let (main_shader, skybox_shader) = shaders::load_shaders(device);

        // 2. Create bind group layouts
        let camera_bgl = layouts::create_camera_bind_group_layout(device)?;
        let shadow_bgl = layouts::create_shadow_bind_group_layout(device)?;
        let texture_bgl = layouts::create_texture_bind_group_layout(device);

        // 3. Create pipeline layouts
        let main_pipeline_layout =
            layouts::create_main_pipeline_layout(device, &camera_bgl, &shadow_bgl, &texture_bgl);
        let skybox_pipeline_layout = layouts::create_skybox_pipeline_layout(device, &camera_bgl);
        let surface_look_bgl = layouts::create_surface_look_bind_group_layout(device);
        let surface_pipeline_layout = layouts::create_surface_pipeline_layout(
            device,
            [&camera_bgl, &shadow_bgl, &texture_bgl],
            &surface_look_bgl,
        );

        // 4. Create render pipelines
        let depth_format = DEPTH_FORMAT;
        let scene_pipeline = |layout, pass, shading| {
            Self::create_main_render_pipeline(
                device,
                &main_shader,
                layout,
                depth_format,
                (pass, shading),
            )
        };
        let main_pipeline =
            scene_pipeline(&main_pipeline_layout, ScenePass::Main, Shading::Material);
        let mirrored_main_pipeline =
            scene_pipeline(&main_pipeline_layout, ScenePass::Planar, Shading::Material);
        let surface_pipeline = scene_pipeline(
            &surface_pipeline_layout,
            ScenePass::Main,
            Shading::SurfaceLook,
        );
        let mirrored_surface_pipeline = scene_pipeline(
            &surface_pipeline_layout,
            ScenePass::Planar,
            Shading::SurfaceLook,
        );
        let skybox_pipeline = Self::create_skybox_render_pipeline(
            device,
            &skybox_shader,
            &skybox_pipeline_layout,
            depth_format,
            ScenePass::Main,
        );
        let planar_skybox_pipeline = Self::create_skybox_render_pipeline(
            device,
            &skybox_shader,
            &skybox_pipeline_layout,
            depth_format,
            ScenePass::Planar,
        );
        let marker_pipeline = marker::create_marker_pipeline(
            device,
            &skybox_pipeline_layout,
            config.format,
            wgpu::PrimitiveTopology::TriangleList,
        );
        let marker_outline_pipeline = marker::create_marker_pipeline(
            device,
            &skybox_pipeline_layout,
            config.format,
            wgpu::PrimitiveTopology::LineList,
        );

        Ok(Self {
            main_shader,
            skybox_shader,
            camera_bgl,
            shadow_bgl,
            texture_bgl,
            surface_look_bgl,
            main_pipeline_layout,
            skybox_pipeline_layout,
            main_pipeline,
            mirrored_main_pipeline,
            surface_pipeline,
            mirrored_surface_pipeline,
            skybox_pipeline,
            planar_skybox_pipeline,
            marker_pipeline,
            marker_outline_pipeline,
            depth_format,
        })
    }

    /// Create the main render pipeline for `pass` and `shading`: the fragment entry is
    /// `fs_main` or `fs_planar` shading from the material, `fs_surface` or `fs_surface_planar`
    /// shading from a look.
    ///
    /// This pipeline:
    /// - Uses vertex and instance buffers (positions, normals, model matrices, materials)
    /// - Enables alpha blending for transparency on the colour target; the main pass's
    ///   surface targets are written unblended
    /// - Culls back faces, clockwise ones in a planar pass
    /// - Writes to depth buffer with the reversed-Z `Greater` comparison
    fn create_main_render_pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        depth_format: wgpu::TextureFormat,
        (pass, shading): (ScenePass, Shading),
    ) -> wgpu::RenderPipeline {
        let (label, fragment_entry) = match (pass, shading) {
            (ScenePass::Main, Shading::Material) => ("render-pipeline", "fs_main"),
            (ScenePass::Planar, Shading::Material) => ("mirrored-render-pipeline", "fs_planar"),
            (ScenePass::Main, Shading::SurfaceLook) => ("surface-pipeline", "fs_surface"),
            (ScenePass::Planar, Shading::SurfaceLook) => {
                ("mirrored-surface-pipeline", "fs_surface_planar")
            }
        };
        let colour = wgpu::ColorTargetState {
            format: crate::tone_map::HDR_FORMAT,
            blend: Some(wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                    operation: wgpu::BlendOperation::Add,
                },
            }),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let targets = pass.targets(colour, wgpu::ColorWrites::ALL);
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[
                    // Vertex positions + normals + AO + geometry type + light level +
                    // block light RGB + sky exposure. Attribute order below must match
                    // `types::Vertex`'s field order exactly — `vertex_attr_array!`
                    // computes each offset by summing the preceding attributes' sizes.
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &MAIN_VERTEX_ATTRIBUTES,
                    }),
                    // Per-instance data: model matrix (4x vec4) + material(u32) + object_type(u32)
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GpuInstance>() as wgpu::BufferAddress,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &MAIN_INSTANCE_ATTRIBUTES,
                    }),
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some(fragment_entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &targets,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: pass.front_face(),
                cull_mode: Some(wgpu::Face::Back),
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(DEPTH_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    /// Create the skybox render pipeline for `pass`.
    ///
    /// This pipeline:
    /// - Uses only vertex buffer (fullscreen quad positions)
    /// - No blending (skybox is opaque background)
    /// - No culling (inside a sphere)
    /// - Doesn't write to depth buffer (renders at far plane)
    /// - Leaves the main pass's surface targets at their clear of 0, so the sky does not
    ///   reflect
    ///
    /// The vertex entry is `vs_main` for the main pass and `vs_planar` for the planar passes.
    fn create_skybox_render_pipeline(
        device: &wgpu::Device,
        shader: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
        depth_format: wgpu::TextureFormat,
        pass: ScenePass,
    ) -> wgpu::RenderPipeline {
        let vertex_entry = match pass {
            ScenePass::Main => "vs_main",
            ScenePass::Planar => "vs_planar",
        };
        let colour = wgpu::ColorTargetState {
            format: crate::tone_map::HDR_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        };
        let targets = pass.targets(colour, wgpu::ColorWrites::empty());
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("skybox-pipeline"),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(vertex_entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[f32; 3]>() as wgpu::BufferAddress,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &targets,
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None, // No culling for skybox
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false), // Don't write depth for skybox
                depth_compare: Some(DEPTH_COMPARE_INCLUSIVE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    }

    // Public accessors

    /// Get the main render pipeline.
    pub fn main_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.main_pipeline
    }

    /// Get the main render pipeline with clockwise front faces, for the planar passes.
    pub fn mirrored_main_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.mirrored_main_pipeline
    }

    /// Get the pipeline that shades from a surface look.
    pub fn surface_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.surface_pipeline
    }

    /// Get the surface-look pipeline with clockwise front faces, for the planar passes.
    pub fn mirrored_surface_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.mirrored_surface_pipeline
    }

    /// Get the surface-look bind group layout (group 3 of the surface pipelines).
    pub fn surface_look_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.surface_look_bgl
    }

    /// Get the skybox render pipeline.
    pub fn skybox_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.skybox_pipeline
    }

    /// Get the skybox pipeline for the planar passes, whose oblique projections need `vs_planar`.
    pub fn planar_skybox_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.planar_skybox_pipeline
    }

    pub fn marker_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.marker_pipeline
    }

    /// Get the marker pipeline that draws box edges as lines.
    pub fn marker_outline_pipeline(&self) -> &wgpu::RenderPipeline {
        &self.marker_outline_pipeline
    }

    /// Get the camera bind group layout.
    pub fn camera_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.camera_bgl
    }

    /// Get the shadow bind group layout.
    pub fn shadow_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.shadow_bgl
    }

    /// Get the base-colour texture bind group layout (group 2 of the main pipeline).
    pub fn texture_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.texture_bgl
    }

    /// Get the depth texture format.
    pub fn depth_format(&self) -> wgpu::TextureFormat {
        self.depth_format
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_state_is_reversed_as_a_set() {
        let state = (
            DEPTH_FORMAT,
            DEPTH_CLEAR,
            DEPTH_COMPARE,
            DEPTH_COMPARE_INCLUSIVE,
        );

        assert_eq!(
            state,
            (
                wgpu::TextureFormat::Depth32Float,
                0.0,
                wgpu::CompareFunction::Greater,
                wgpu::CompareFunction::GreaterEqual,
            )
        );
        assert_eq!(
            (
                crate::shadow::SHADOW_DEPTH_FORMAT,
                crate::shadow::SHADOW_DEPTH_CLEAR,
                crate::shadow::SHADOW_DEPTH_COMPARE,
            ),
            (
                wgpu::TextureFormat::Depth32Float,
                1.0,
                wgpu::CompareFunction::Less,
            ),
            "the shadow pass keeps forward depth"
        );
    }
}

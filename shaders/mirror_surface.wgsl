// Mirror surface: one reflective rectangle drawn into the HDR target over the main pass.
// It shows its slot's planar reflection, or with mirrors off the sky along the reflected
// view. Concatenated after sky.wgsl, whose sky_gradient it shares.

struct Camera {
    vp0: vec4<f32>,
    vp1: vec4<f32>,
    vp2: vec4<f32>,
    vp3: vec4<f32>,
    cam_pos: vec4<f32>,  // xyz = camera position, w = view-height cut
}

struct Lighting {
    sun_direction: vec4<f32>,
    sun_color: vec4<f32>,
    moon_direction: vec4<f32>,
    moon_color: vec4<f32>,
    ambient: vec4<f32>,
    time_of_day: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_ground: vec4<f32>,
}

// Matches `PlaneSurfaceGpu`.
struct PlaneSurface {
    origin: vec4<f32>,      // xyz = rectangle centre
    right_half: vec4<f32>,  // xyz = right * first half extent
    up_half: vec4<f32>,     // xyz = up * second half extent
    params: vec4<f32>,      // x = source: 0 sky, 1 planar texture
}

@group(0) @binding(0)
var<uniform> camera: Camera;

@group(0) @binding(2)
var<uniform> lighting: Lighting;

@group(1) @binding(0)
var<uniform> plane: PlaneSurface;

@group(1) @binding(1)
var reflection_texture: texture_2d<f32>;

@group(1) @binding(2)
var reflection_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) clip: vec4<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32) -> VertexOutput {
    // Two triangles over the rectangle, counter-clockwise seen from the normal side.
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vertex % 6u];
    let world = plane.origin.xyz + plane.right_half.xyz * corner.x + plane.up_half.xyz * corner.y;
    let vp = mat4x4<f32>(camera.vp0, camera.vp1, camera.vp2, camera.vp3);

    var out: VertexOutput;
    out.clip_position = vp * vec4<f32>(world, 1.0);
    out.world_pos = world;
    out.clip = out.clip_position;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (in.world_pos.y > camera.cam_pos.w) {
        discard;
    }

    if (plane.params.x > 0.5) {
        // A point on the plane reflects to itself, so the mirrored camera drew it at this
        // same screen position: sample the reflection at this pixel's own screen UV.
        let ndc = in.clip.xy / in.clip.w;
        let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        let reflected = textureSampleLevel(reflection_texture, reflection_sampler, uv, 0.0);
        return vec4<f32>(reflected.rgb, 1.0);
    }

    // right x up is the plane normal for an orthonormal pair.
    let normal = normalize(cross(plane.right_half.xyz, plane.up_half.xyz));
    let view = normalize(in.world_pos - camera.cam_pos.xyz);
    let sky = sky_gradient(
        reflect(view, normal),
        lighting.sky_zenith.xyz,
        lighting.sky_horizon.xyz,
        lighting.sky_ground.xyz
    );
    return vec4<f32>(sky, 1.0);
}

// Screen-space reflection composite: drawn additively over the HDR target, it swaps the sky
// reflection the main pass added for the traced hit, weighted by the hit's confidence `a`:
// K * a * ssr - a * sky_term. Where `a` is 0 the pixel is untouched, so a ray that leaves the
// screen fades to the sky reflection with no seam. At Low the half-size trace is sampled
// bilinearly.
// Concatenated after sky.wgsl, reflection.wgsl and octahedral.wgsl, so it computes the sky
// term exactly as the main pass did.

// Mirrors `SsrGpu`.
struct Ssr {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // xyz = camera position, w = view-height cut
    cam_pos: vec4<f32>,
    // x = max steps, y = max distance (m), z = thickness (m), w = quality (1 Low, 2 High)
    params: vec4<f32>,
}

// Mirrors `LightingGpu`.
struct Lighting {
    sun_direction: vec4<f32>,
    sun_color: vec4<f32>,
    moon_direction: vec4<f32>,
    moon_color: vec4<f32>,
    ambient: vec4<f32>,
    params: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_ground: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> ssr: Ssr;

@group(0) @binding(1)
var depth_texture: texture_depth_2d;

@group(0) @binding(2)
var surface_a_texture: texture_2d<f32>;

@group(0) @binding(3)
var surface_b_texture: texture_2d<f32>;

@group(0) @binding(4)
var trace_texture: texture_2d<f32>;

@group(0) @binding(5)
var trace_sampler: sampler;

@group(0) @binding(6)
var<uniform> lighting: Lighting;

@vertex
fn vs_main(@builtin(vertex_index) vertex_index: u32) -> @builtin(position) vec4<f32> {
    // One oversized triangle covering the viewport: (-1,-1), (3,-1), (-1,3).
    let x = f32(i32(vertex_index & 1u) * 4 - 1);
    let y = f32(i32(vertex_index >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(frag_coord.xy);
    let surface_b = textureLoad(surface_b_texture, pixel, 0);
    let f0 = surface_b.rgb;
    let depth = textureLoad(depth_texture, pixel, 0);
    // Reversed-Z: depth 0 is the sky.
    if (all(f0 <= vec3<f32>(0.0)) || depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    let uv = frag_coord.xy / vec2<f32>(textureDimensions(depth_texture));
    let traced = textureSampleLevel(trace_texture, trace_sampler, uv, 0.0);
    let a = traced.a;
    if (a <= 0.0) {
        return vec4<f32>(0.0);
    }

    let surface_a = textureLoad(surface_a_texture, pixel, 0);
    let n = oct_decode(surface_a.xy);
    let r = surface_a.z;
    let ao = surface_a.w;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let world = ssr.inv_view_proj * ndc;
    let v = normalize(ssr.cam_pos.xyz - world.xyz / world.w);

    let k = reflection_weight(f0, r, n, v, ao);
    let sky_term = sky_reflection(f0, r, n, v, ao, surface_b.a);
    // `traced.rgb` is premultiplied by `a`.
    return vec4<f32>(k * traced.rgb - a * sky_term, 0.0);
}

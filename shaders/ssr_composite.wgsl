// Screen-space reflection composite: drawn additively over the HDR target, it swaps the sky
// reflection the main pass added for the traced hit, weighted by the hit's confidence `a`:
// K * a * ssr - a * sky_term. Where `a` is 0 the pixel is untouched, so a ray that leaves the
// screen fades to the sky reflection with no seam. At Low the half-size trace is sampled
// bilinearly.
// Holds verbatim copies of sky.wgsl, reflection.wgsl and octahedral.wgsl, so it computes the
// sky term exactly as the main pass did (a test in pipeline/shaders.rs keeps them in step).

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

// Sky gradient shared by the skybox and by surface reflections, so a mirror shows the sky
// the player sees. Sun and moon disks are not part of it.
fn sky_gradient(dir: vec3<f32>, zenith: vec3<f32>, horizon: vec3<f32>, ground: vec3<f32>) -> vec3<f32> {
    if (dir.y > 0.0) {
        return mix(horizon, zenith, smoothstep(0.0, 0.6, dir.y));
    }
    return mix(horizon, ground, smoothstep(0.0, 0.3, -dir.y));
}

// Sky reflection shared by the main pass, which adds it, and the SSR composite, which swaps
// it for the screen-space hit, so both compute the same term. Needs `lighting` and
// `sky_gradient` declared before it.

// Valve ambient cube (Mitchell et al. 2006): six colours weighted by the squared normal.
// The palette is the same at every azimuth, so +-X and +-Z share the horizon colour.
fn sky_ambient_cube(n: vec3<f32>) -> vec3<f32> {
    let n2 = n * n;
    let vertical = select(lighting.sky_ground.xyz, lighting.sky_zenith.xyz, n.y >= 0.0);
    return (n2.x + n2.z) * lighting.sky_horizon.xyz + n2.y * vertical;
}

// How much of the environment a surface with Fresnel reflectance `f0` and roughness `r`
// (0 = mirror) reflects toward the eye: the Fresnel term, dimmed with roughness, times AO.
fn reflection_weight(f0: vec3<f32>, r: f32, n: vec3<f32>, v: vec3<f32>, ao: f32) -> vec3<f32> {
    let fresnel = f0 + (max(vec3(1.0 - r), f0) - f0) * pow(1.0 - saturate(dot(n, v)), 5.0);
    return fresnel * mix(1.0, 0.4, r) * ao;
}

// Sky mirrored by a surface with Fresnel reflectance `f0` and roughness `r` (0 = mirror).
// Rough surfaces bend the reflection toward the normal and blur it toward the ambient cube.
// Sky exposure scales it outright, so a covered surface reflects exactly nothing.
fn sky_reflection(
    f0: vec3<f32>,
    r: f32,
    n: vec3<f32>,
    v: vec3<f32>,
    ao: f32,
    sky_exposed: f32,
) -> vec3<f32> {
    let refl = reflect(-v, n);
    let dominant = normalize(mix(refl, n, r * r));
    let env = mix(
        sky_gradient(
            dominant,
            lighting.sky_zenith.xyz,
            lighting.sky_horizon.xyz,
            lighting.sky_ground.xyz
        ),
        sky_ambient_cube(n),
        r
    );
    return reflection_weight(f0, r, n, v, ao) * env * sky_exposed;
}

// Octahedral unit-vector encoding (Cigolle et al. 2014): the main pass writes the world
// normal to its surface attachment in two channels, and the SSR passes read it back.

// `n` (unit length) to a point in [-1, 1]^2.
fn oct_encode(n: vec3<f32>) -> vec2<f32> {
    let p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    if (n.z >= 0.0) {
        return p;
    }
    return (1.0 - abs(p.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
}

// The unit vector `oct_encode` mapped to `e`.
fn oct_decode(e: vec2<f32>) -> vec3<f32> {
    let z = 1.0 - abs(e.x) - abs(e.y);
    let t = max(-z, 0.0);
    let xy = e - t * select(vec2<f32>(-1.0), vec2<f32>(1.0), e >= vec2<f32>(0.0));
    return normalize(vec3<f32>(xy, z));
}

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

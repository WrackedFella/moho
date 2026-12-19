// Screen-space reflection trace: per reflecting pixel, march the reflected view ray in world
// space against the depth buffer and write the HDR colour it hits (rgb) with a confidence
// (a). Draws into a target at full size (High) or half size (Low).
// Holds a verbatim copy of octahedral.wgsl (a test in pipeline/shaders.rs keeps it in step).

// Mirrors `SsrGpu`.
struct Ssr {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // xyz = camera position, w = view-height cut
    cam_pos: vec4<f32>,
    // x = max steps, y = max distance (m), z = thickness (m), w = quality (1 Low, 2 High)
    params: vec4<f32>,
}

@group(0) @binding(0)
var<uniform> ssr: Ssr;

@group(0) @binding(1)
var depth_texture: texture_depth_2d;

@group(0) @binding(2)
var hdr_texture: texture_2d<f32>;

@group(0) @binding(3)
var surface_a_texture: texture_2d<f32>;

@group(0) @binding(4)
var surface_b_texture: texture_2d<f32>;

// Binary-search steps that refine a hit between the last miss and the first hit.
const REFINE_STEPS: u32 = 4u;
// Fraction of the screen, at each edge, over which a hit fades out.
const EDGE_FADE: f32 = 0.1;
// Fraction of the max distance past which a hit starts to fade out.
const LENGTH_FADE_START: f32 = 0.5;
// Roughness band over which reflections fade out.
const ROUGH_FADE_START: f32 = 0.4;
const ROUGH_FADE_END: f32 = 0.8;
// Metres the ray starts off the surface along its normal, so it does not hit itself.
const START_OFFSET: f32 = 0.02;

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

// The world position the buffer depth `depth` at screen `uv` unprojects to.
fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let world = ssr.inv_view_proj * ndc;
    return world.xyz / world.w;
}

// Where a world point lands on screen.
struct Projected {
    pixel: vec2<i32>,
    uv: vec2<f32>,
    // False when the point is off screen or in front of the near plane.
    on_screen: bool,
}

fn project(p: vec3<f32>, size: vec2<f32>) -> Projected {
    let clip = ssr.view_proj * vec4<f32>(p, 1.0);
    let ndc = clip.xyz / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    // Reversed-Z: depth rises toward the eye and passes 1 in front of the near plane.
    let on_screen = clip.w > 0.0 && ndc.z <= 1.0 && all(uv >= vec2<f32>(0.0)) && all(uv < vec2<f32>(1.0));
    return Projected(vec2<i32>(uv * size), uv, on_screen);
}

// How far behind the depth buffer's surface the point `p`, projected to `at`, lies, in
// metres from the eye; negative in front of it. The hit rule is `step_hits` in ssr.rs.
struct Behind {
    metres: f32,
    // False on sky depth, which has no surface.
    ok: bool,
}

fn behind_surface(p: vec3<f32>, at: Projected) -> Behind {
    let depth = textureLoad(depth_texture, at.pixel, 0);
    // Reversed-Z: depth 0 is the sky, which reconstructs to infinity and never hits.
    if (depth <= 0.0) {
        return Behind(0.0, false);
    }
    let eye = ssr.cam_pos.xyz;
    let surface_distance = length(world_at(at.uv, depth) - eye);
    return Behind(length(p - eye) - surface_distance, true);
}

@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    let full = textureDimensions(depth_texture);
    let size = vec2<f32>(full);
    let scale = select(2.0, 1.0, ssr.params.w >= 2.0);
    let pixel = min(vec2<i32>(frag_coord.xy * scale), vec2<i32>(full) - 1);

    let f0 = textureLoad(surface_b_texture, pixel, 0).rgb;
    let depth = textureLoad(depth_texture, pixel, 0);
    if (all(f0 <= vec3<f32>(0.0)) || depth <= 0.0) {
        return vec4<f32>(0.0);
    }
    let surface = textureLoad(surface_a_texture, pixel, 0);
    let roughness = surface.z;
    let rough_fade = 1.0 - smoothstep(ROUGH_FADE_START, ROUGH_FADE_END, roughness);
    if (rough_fade <= 0.0) {
        return vec4<f32>(0.0);
    }

    let uv = (vec2<f32>(pixel) + 0.5) / size;
    let n = oct_decode(surface.xy);
    let origin = world_at(uv, depth) + n * START_OFFSET;
    let dir = reflect(normalize(origin - ssr.cam_pos.xyz), n);

    let steps = u32(ssr.params.x);
    let max_distance = ssr.params.y;
    let thickness = ssr.params.z;
    let step_length = max_distance / max(f32(steps), 1.0);

    var miss_t = 0.0;
    var hit_t = -1.0;
    for (var i = 1u; i <= steps; i++) {
        let t = f32(i) * step_length;
        let at = project(origin + dir * t, size);
        if (!at.on_screen) {
            break;
        }
        let behind = behind_surface(origin + dir * t, at);
        if (behind.ok && behind.metres >= 0.0 && behind.metres < thickness) {
            hit_t = t;
            break;
        }
        miss_t = t;
    }
    if (hit_t < 0.0) {
        return vec4<f32>(0.0);
    }

    var lo = miss_t;
    var hi = hit_t;
    for (var i = 0u; i < REFINE_STEPS; i++) {
        let mid = 0.5 * (lo + hi);
        let at = project(origin + dir * mid, size);
        let behind = behind_surface(origin + dir * mid, at);
        if (at.on_screen && behind.ok && behind.metres >= 0.0) {
            hi = mid;
        } else {
            lo = mid;
        }
    }

    let hit = project(origin + dir * hi, size);
    let colour = textureLoad(hdr_texture, hit.pixel, 0).rgb;
    let edge = min(hit.uv, 1.0 - hit.uv);
    let edge_fade = saturate(min(edge.x, edge.y) / EDGE_FADE);
    let length_fade = 1.0 - smoothstep(LENGTH_FADE_START, 1.0, hi / max_distance);
    let confidence = edge_fade * length_fade * rough_fade;
    // Premultiplied, so Low's bilinear sampling of a hit next to a miss stays consistent.
    return vec4<f32>(colour * confidence, confidence);
}

// Water surface: one water rectangle drawn into the HDR target after the main pass, mirror
// surfaces and the scene copy. It bends the bottom through moving ripples, absorbs light
// with depth, reflects the planar pass (or the sky) by Fresnel and fades in at the shore.
// Concatenated after sky.wgsl and reflection.wgsl, whose `sky_gradient` and
// `reflection_weight` it shares.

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

// Matches `WaterSurfaceGpu`.
struct WaterSurface {
    origin_clock: vec4<f32>,     // xyz = rectangle centre, w = ripple clock in seconds
    right_half: vec4<f32>,       // xyz = right * first half extent
    up_half: vec4<f32>,          // xyz = up * second half extent
    normal_slot: vec4<f32>,      // xyz = plane normal, w = planar slot index, -1 for the sky
    shallow_clarity: vec4<f32>,  // xyz = shallow tint, w = clarity in metres
    deep_shore: vec4<f32>,       // xyz = deep tint, w = shore fade in metres
    ripple: vec4<f32>,           // x = strength, y = scale in metres, z = speed in m/s
}

struct SceneView {
    inv_view_proj: mat4x4<f32>,
}

// Tuning constants, all in one place.
// Seconds after which the ripple clock wraps; equals `RIPPLE_PERIOD` in Rust.
const RIPPLE_PERIOD: f32 = 256.0;
// Screen UV shift per unit of ripple slope when bending the bottom, before the shore fade.
const REFRACTION_UV: f32 = 0.03;
// Screen UV shift per unit of ripple slope when sampling the planar reflection.
const REFLECTION_UV: f32 = 0.02;
// Fresnel reflectance of water at normal incidence.
const WATER_F0: f32 = 0.02;
// Thickness of water over the sky, where the depth buffer holds no surface.
const SKY_THICKNESS: f32 = 10000.0;
// Number of ripple waves summed.
const WAVE_COUNT: u32 = 4u;

// Direction of each wave in the plane's (right, up) basis; each is a unit vector.
const WAVE_DIRECTIONS = array<vec2<f32>, 4>(
    vec2<f32>(1.0, 0.0),
    vec2<f32>(0.6, 0.8),
    vec2<f32>(-0.8, 0.6),
    vec2<f32>(-0.28, -0.96),
);
// Wavelength of each wave relative to `ripple_scale`.
const WAVE_WAVELENGTHS = array<f32, 4>(1.0, 0.63, 0.41, 0.27);
// Share of the summed slope each wave carries; they add to 1.
const WAVE_WEIGHTS = array<f32, 4>(0.4, 0.3, 0.2, 0.1);

const TAU: f32 = 6.2831855;

@group(0) @binding(0)
var<uniform> camera: Camera;

@group(0) @binding(2)
var<uniform> lighting: Lighting;

@group(1) @binding(0)
var<uniform> water: WaterSurface;

@group(1) @binding(1)
var scene_colour: texture_2d<f32>;

@group(1) @binding(2)
var scene_depth: texture_depth_2d;

@group(1) @binding(3)
var reflection_texture: texture_2d<f32>;

@group(1) @binding(4)
var scene_sampler: sampler;

@group(1) @binding(5)
var<uniform> scene_view: SceneView;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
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
    let world = water.origin_clock.xyz
        + water.right_half.xyz * corner.x
        + water.up_half.xyz * corner.y;
    let vp = mat4x4<f32>(camera.vp0, camera.vp1, camera.vp2, camera.vp3);

    var out: VertexOutput;
    out.clip_position = vp * vec4<f32>(world, 1.0);
    out.world_pos = world;
    return out;
}

// Slope of the ripple surface along the plane's (right, up) axes at plane coordinates `p`.
// Each wave's phase moves a whole number of cycles per `RIPPLE_PERIOD`, so the clock's wrap
// shows no jump.
fn ripple_slope(p: vec2<f32>, clock: f32) -> vec2<f32> {
    let scale = water.ripple.y;
    let speed = water.ripple.z;
    var slope = vec2<f32>(0.0, 0.0);
    for (var i = 0u; i < WAVE_COUNT; i = i + 1u) {
        let wavelength = scale * WAVE_WAVELENGTHS[i];
        let cycles = round(speed / wavelength * RIPPLE_PERIOD);
        let phase = TAU * dot(WAVE_DIRECTIONS[i], p) / wavelength
            - TAU * cycles * clock / RIPPLE_PERIOD;
        slope = slope + WAVE_DIRECTIONS[i] * (WAVE_WEIGHTS[i] * cos(phase));
    }
    return slope;
}

// The scene depth at screen position `uv`.
fn depth_at(uv: vec2<f32>) -> f32 {
    let size = vec2<f32>(textureDimensions(scene_depth));
    let texel = clamp(vec2<i32>(uv * size), vec2<i32>(0, 0), vec2<i32>(size) - vec2<i32>(1, 1));
    return textureLoad(scene_depth, texel, 0);
}

// The world point the scene holds at `uv`, with reversed-Z `depth` above 0.
fn world_at(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let p = scene_view.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    return p.xyz / p.w;
}

// Metres of water between the surface point `surface` and the scene at `uv`, along `view`;
// negative when the scene point there is nearer the eye than the surface.
fn signed_thickness(uv: vec2<f32>, surface: vec3<f32>, view: vec3<f32>) -> f32 {
    let depth = depth_at(uv);
    if (depth <= 0.0) {
        return SKY_THICKNESS;
    }
    return dot(world_at(uv, depth) - surface, view);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    if (in.world_pos.y > camera.cam_pos.w) {
        discard;
    }

    let size = vec2<f32>(textureDimensions(scene_depth));
    let uv = in.clip_position.xy / size;
    let clarity = water.shallow_clarity.w;
    let shore_fade = water.deep_shore.w;
    let view = normalize(in.world_pos - camera.cam_pos.xyz);

    // 1. Ripple normal, from the slope in the plane's basis.
    let right = normalize(water.right_half.xyz);
    let up = normalize(water.up_half.xyz);
    let offset = in.world_pos - water.origin_clock.xyz;
    let slope = ripple_slope(vec2<f32>(dot(offset, right), dot(offset, up)), water.origin_clock.w);
    let slope_world = right * slope.x + up * slope.y;
    let normal = normalize(water.normal_slot.xyz + water.ripple.x * slope_world);

    // 2. Thickness of the water straight behind the surface.
    let unbent = max(signed_thickness(uv, in.world_pos, view), 0.0);

    // 3. Refraction: bend the lookup by the slope, fading to none at the shore, and fall
    // back to the unbent one when the bent lookup lands on something in front of the water.
    let shore = saturate(unbent / shore_fade);
    let bent_uv = uv + slope_world.xz * (REFRACTION_UV * shore);
    let bent_thickness = signed_thickness(bent_uv, in.world_pos, view);
    let in_front = bent_thickness < 0.0;
    let bottom_uv = select(bent_uv, uv, in_front);
    let thickness = select(bent_thickness, unbent, in_front);

    // 4. Absorption: the bottom shows through thin water, deep water tends to `deep`.
    let transmitted = exp2(-thickness / clarity);
    let bottom = textureSampleLevel(scene_colour, scene_sampler, bottom_uv, 0.0).rgb;
    let under = bottom * transmitted * water.shallow_clarity.xyz
        + water.deep_shore.xyz * (1.0 - transmitted);

    // 5. Reflection: Fresnel on the ripple normal over the planar texture or the sky.
    let fresnel = reflection_weight(vec3<f32>(WATER_F0), 0.0, normal, -view, 1.0).x;
    var reflected: vec3<f32>;
    if (water.normal_slot.w >= 0.0) {
        reflected = textureSampleLevel(
            reflection_texture,
            scene_sampler,
            uv + slope_world.xz * REFLECTION_UV,
            0.0
        ).rgb;
    } else {
        reflected = sky_gradient(
            reflect(view, normal),
            lighting.sky_zenith.xyz,
            lighting.sky_horizon.xyz,
            lighting.sky_ground.xyz
        );
    }
    let surface_colour = mix(under, reflected, fresnel);

    // 6. Shore: blend over the scene by thickness so the edge fades in with no seam.
    let behind = textureSampleLevel(scene_colour, scene_sampler, uv, 0.0).rgb;
    return vec4<f32>(mix(behind, surface_colour, saturate(thickness / shore_fade)), 1.0);
}

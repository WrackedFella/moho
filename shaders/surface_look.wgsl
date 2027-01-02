// Surface looks: a colour and an optional repeating texture for each surface name, laid on
// the surface from world position alone so neighbouring meshes line up.

// Bits 16 and up of object_type carry the look's index. Mirrors LOOK_SHIFT in surface_looks.rs.
const LOOK_SHIFT: u32 = 16u;
// The layer of a look without a texture. Mirrors NO_LAYER in surface_looks.rs.
const NO_LAYER: u32 = 0xffffffffu;

// One look, 32 bytes. Mirrors LookRow in surface_looks.rs.
struct SurfaceLook {
    // Linear RGB; multiplies the texture.
    colour: vec3<f32>,
    // Layer of look_textures, or NO_LAYER.
    layer: u32,
    // Texture repeats a metre: 1 / the metres one repeat covers.
    per_metre: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

@group(3) @binding(0)
var<storage, read> surface_looks: array<SurfaceLook>;

@group(3) @binding(1)
var look_textures: texture_2d_array<f32>;

@group(3) @binding(2)
var look_sampler: sampler;

// The look an instance carries.
fn look_index(object_type: u32) -> u32 {
    return object_type >> LOOK_SHIFT;
}

// Share of the x, y and z projections for a surface with this normal. Faces within 30
// degrees of an axis read that projection alone; between 30 and 60 degrees two share, so
// rounded rock shows no edge. The shares sum to 1.
fn look_weights(normal: vec3<f32>) -> vec3<f32> {
    let facing = max(abs(normal) - vec3<f32>(0.5), vec3<f32>(0.0));
    let squared = facing * facing;
    return squared / (squared.x + squared.y + squared.z);
}

// Where world position p falls on the plane of projection `axis` (0 = x, 1 = y, 2 = z), in
// metres. Walls run texture v down as y goes up, so the texture stands upright. Linear in
// p, so the same function turns a screen derivative of p into one of the position.
fn look_position(axis: u32, p: vec3<f32>) -> vec2<f32> {
    let x_plane = vec2<f32>(p.z, -p.y);
    let y_plane = vec2<f32>(p.x, p.z);
    let z_plane = vec2<f32>(p.x, -p.y);
    return select(select(x_plane, y_plane, axis == 1u), z_plane, axis == 2u);
}

// Where world position p falls on the texture of projection `axis`, in repeats: metres
// times the look's per_metre.
fn look_uv(axis: u32, p: vec3<f32>, per_metre: f32) -> vec2<f32> {
    return look_position(axis, p) * per_metre;
}

// The colour of `look` at world position p on a surface with unit normal n; dx and dy are
// p's screen-space derivatives, taken by the caller in uniform control flow. Projections of
// weight 0 are not read.
fn look_colour(
    look: SurfaceLook,
    p: vec3<f32>,
    n: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
) -> vec3<f32> {
    if (look.layer == NO_LAYER) {
        return look.colour;
    }
    let weights = look_weights(n);
    var texel = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        let weight = weights[axis];
        if (weight > 0.0) {
            let uv = look_uv(axis, p, look.per_metre);
            let uv_dx = look_uv(axis, dx, look.per_metre);
            let uv_dy = look_uv(axis, dy, look.per_metre);
            texel += weight * textureSampleGrad(look_textures, look_sampler, uv, look.layer, uv_dx, uv_dy).rgb;
        }
    }
    return look.colour * texel;
}

// A look is matte and does not glow: its material has no gloss, fuzz or emission. Called
// from the entry points before any branch, so the derivatives stay in uniform control flow.
fn surface_shaded(in: VsOut) -> Shaded {
    let dx = dpdx(in.world_pos);
    let dy = dpdy(in.world_pos);
    let last = arrayLength(&surface_looks) - 1u;
    let look = surface_looks[min(look_index(in.object_type), last)];
    let albedo = look_colour(look, in.world_pos, normalize(in.normal), dx, dy);
    return shade(in, albedo, Material(vec4<f32>(albedo, 0.0), vec4<f32>(0.0)));
}

@fragment
fn fs_surface(in: VsOut) -> Shaded {
    return surface_shaded(in);
}

// The planar passes' entry point: their targets hold colour only.
@fragment
fn fs_surface_planar(in: VsOut) -> @location(0) vec4<f32> {
    return surface_shaded(in).color;
}

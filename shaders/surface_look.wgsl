// Surface looks (group 3): a level surface coloured by its name's look, its texture laid from
// world position so no mesh needs texture coordinates.

// Mirrors SurfaceLookGpu.
struct SurfaceLook {
    colour: vec3<f32>,
    tiles_per_metre: f32,
    // Layer of look_textures; NO_LAYER for a look without a texture.
    layer: u32,
}

const NO_LAYER: u32 = 0xffffffffu;
// Bits 16 and up of object_type: the index of the draw's look. Mirrors LOOK_SHIFT in
// surface_looks.rs.
const LOOK_SHIFT: u32 = 16u;
// A projection counts once the surface faces its axis by more than this: a slope under 30
// degrees reads one projection, and floor turns into wall between 30 and 60 degrees.
const PROJECTION_START: f32 = 0.5;

@group(3) @binding(0)
var<storage, read> surface_looks: array<SurfaceLook>;

@group(3) @binding(1)
var look_textures: texture_2d_array<f32>;

@group(3) @binding(2)
var look_sampler: sampler;

// Share of the projections along x, y and z for a unit normal; they add up to 1.
fn look_weights(normal: vec3<f32>) -> vec3<f32> {
    // The largest component of a unit vector is at least 0.577, so the sum is never 0.
    let facing = max(abs(normal) - vec3<f32>(PROJECTION_START), vec3<f32>(0.0));
    let squared = facing * facing;
    return squared / (squared.x + squared.y + squared.z);
}

// Metres across and down the texture at `p`, seen along `axis` (0 = x, 1 = y, 2 = z). Linear
// in `p`, so it maps screen derivatives too. Walls read down the texture as y falls.
fn look_position(axis: u32, p: vec3<f32>) -> vec2<f32> {
    let side = select(vec2<f32>(p.x, -p.y), vec2<f32>(p.z, -p.y), axis == 0u);
    return select(side, vec2<f32>(p.x, p.z), axis == 1u);
}

// A look's unlit colour at world position `p`. Takes `p`'s screen derivatives, so it may be
// called inside a branch.
fn look_colour(look: SurfaceLook, p: vec3<f32>, normal: vec3<f32>, ddx: vec3<f32>, ddy: vec3<f32>) -> vec3<f32> {
    if (look.layer == NO_LAYER) {
        return look.colour;
    }
    let weights = look_weights(normal);
    var texel = vec3<f32>(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        if (weights[axis] > 0.0) {
            texel += weights[axis] * textureSampleGrad(
                look_textures,
                look_sampler,
                look_position(axis, p) * look.tiles_per_metre,
                look.layer,
                look_position(axis, ddx) * look.tiles_per_metre,
                look_position(axis, ddy) * look.tiles_per_metre,
            ).rgb;
        }
    }
    return look.colour * texel;
}

fn shade_surface(in: VsOut) -> Shaded {
    let ddx = dpdx(in.world_pos);
    let ddy = dpdy(in.world_pos);
    let look = surface_looks[in.object_type >> LOOK_SHIFT];
    let colour = look_colour(look, in.world_pos, normalize(in.normal), ddx, ddy);
    // Matte, and not emissive.
    return shade(in, Material(vec4<f32>(colour, 0.0), vec4<f32>(0.0)), colour);
}

@fragment
fn fs_surface(in: VsOut) -> Shaded {
    return shade_surface(in);
}

@fragment
fn fs_surface_planar(in: VsOut) -> @location(0) vec4<f32> {
    return shade_surface(in).color;
}

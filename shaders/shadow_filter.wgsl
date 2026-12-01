// Shadow-map lookup: projection into a cascade layer, then the fixed-grid PCF filter (Low, Medium)
// or the blocker search and penumbra-sized filter (High, Ultra).
// Every pixel uses the same tap pattern, so the filter adds no noise and an edge does not crawl.

// Widest filter radius in texels; `metadata.z` is clamped to it.
const SHADOW_MAX_FILTER_RADIUS: f32 = 3.0;
// Floor of |n.(a x b)| as a fraction of |a x b|: bounds the receiver-plane gradient of a
// surface within about 84 degrees of edge-on to the light.
const PLANE_BIAS_MIN_COS: f32 = 0.1;
// Golden angle in radians: the step between Vogel-disc taps.
const VOGEL_ANGLE: f32 = 2.39996323;
// Depth, in texels of plane gradient, a tap must lie in front of the receiver to count as a blocker.
const BLOCKER_MARGIN_TEXELS: f32 = 2.0;

// Light-depth change per texel step in u and v across the receiver's plane (normal `n`), so a
// tap away from the centre compares at the receiver's own depth there instead of acne.
// Built from the layer matrix, not screen derivatives: it runs inside the divergent cascade pick.
fn shadow_plane_gradient(m: mat4x4<f32>, n: vec3<f32>, map_size: f32) -> vec2<f32> {
    // World-space gradients of u, v (flipped: texture y points down) and depth.
    let a = vec3<f32>(m[0][0], m[1][0], m[2][0]) * 0.5;
    let b = vec3<f32>(m[0][1], m[1][1], m[2][1]) * -0.5;
    let c = vec3<f32>(m[0][2], m[1][2], m[2][2]);

    let ab = cross(a, b);
    let raw = dot(n, ab);
    let floor_mag = PLANE_BIAS_MIN_COS * length(ab);
    let denom = select(-1.0, 1.0, raw >= 0.0) * max(abs(raw), floor_mag);

    return vec2<f32>(dot(n, cross(c, b)), dot(n, cross(a, c))) / (denom * map_size);
}

// Tent-weighted (2r+1)^2 grid of hardware 2x2 compares at integer texel offsets; r = 0 is one tap.
fn shadow_pcf(layer: u32, uv: vec2<f32>, z_ref: f32, plane_grad: vec2<f32>, radius: i32, map_size: f32) -> f32 {
    let texel = 1.0 / map_size;
    var sum = 0.0;
    for (var y = -radius; y <= radius; y++) {
        let row_weight = f32(radius + 1 - abs(y));
        for (var x = -radius; x <= radius; x++) {
            let offset = vec2<f32>(f32(x), f32(y));
            let weight = f32(radius + 1 - abs(x)) * row_weight;
            let depth = clamp(z_ref + dot(plane_grad, offset), 0.0, 1.0);
            sum += weight * textureSampleCompareLevel(
                shadow_map,
                shadow_sampler,
                uv + offset * texel,
                i32(layer),
                depth
            );
        }
    }
    // The tent's weights sum to (r+1)^2 along each axis.
    let side = f32(radius + 1);
    return sum / (side * side * side * side);
}

// Offset in texels of tap `i` of `count` on a Vogel disc of `radius`: the same for every pixel.
fn vogel_offset(i: u32, count: f32, radius: f32) -> vec2<f32> {
    let r = radius * sqrt((f32(i) + 0.5) / count);
    let theta = f32(i) * VOGEL_ANGLE;
    return r * vec2<f32>(cos(theta), sin(theta));
}

// Blocker search then filter, sized from the blocker-to-receiver distance in metres. An
// orthographic depth is linear in distance, so `depth_range` turns a depth difference into metres
// and the penumbra radius is `d * tan(angular radius)`, in texels of this cascade.
fn shadow_pcss(
    layer: u32,
    uv: vec2<f32>,
    z_ref: f32,
    plane_grad: vec2<f32>,
    map_size: f32,
    texel_world: f32,
    depth_range: f32
) -> f32 {
    let texel = 1.0 / map_size;
    let max_radius = shadow_data.pcss.z;
    let blocker_count = shadow_data.pcss.x;
    let filter_count = shadow_data.pcss.y;
    let blocker_taps = u32(blocker_count);
    let filter_taps = u32(filter_count);
    let margin = BLOCKER_MARGIN_TEXELS * length(plane_grad);
    let last = i32(map_size) - 1;

    var blocker_sum = 0.0;
    var blockers = 0.0;
    for (var i = 0u; i < blocker_taps; i++) {
        let offset = vogel_offset(i, blocker_count, max_radius);
        let coord = clamp(vec2<i32>(floor((uv + offset * texel) * map_size)), vec2<i32>(0), vec2<i32>(last));
        let blocker = textureLoad(shadow_map, coord, i32(layer), 0);
        let receiver = clamp(z_ref + dot(plane_grad, offset), 0.0, 1.0);
        if (blocker < receiver - margin) {
            blocker_sum += blocker;
            blockers += 1.0;
        }
    }
    if (blockers == 0.0) {
        return 1.0;
    }

    let distance_m = (z_ref - blocker_sum / blockers) * depth_range;
    let radius = clamp(distance_m * shadow_data.metadata.y / texel_world, shadow_data.metadata.z, max_radius);

    var lit = 0.0;
    for (var i = 0u; i < filter_taps; i++) {
        let offset = vogel_offset(i, filter_count, radius);
        let depth = clamp(z_ref + dot(plane_grad, offset), 0.0, 1.0);
        lit += textureSampleCompareLevel(shadow_map, shadow_sampler, uv + offset * texel, i32(layer), depth);
    }
    return lit / filter_count;
}

// Shadow factor (1 = lit) of `world_pos` in one cascade layer; `normal` is the geometric normal.
fn sample_light_shadow(layer: u32, world_pos: vec3<f32>, normal: vec3<f32>, bias: f32) -> f32 {
    let m = shadow_data.matrices[layer];
    let light_space_pos = m * vec4<f32>(world_pos, 1.0);
    var proj_coords = light_space_pos.xyz / light_space_pos.w;

    // XY are in clip space (-1..1) with y up; Z is already 0..1 (the cascade projections are zero-to-one).
    proj_coords.x = proj_coords.x * 0.5 + 0.5;
    proj_coords.y = 1.0 - (proj_coords.y * 0.5 + 0.5);

    if (proj_coords.x < 0.0 || proj_coords.x > 1.0 ||
        proj_coords.y < 0.0 || proj_coords.y > 1.0 ||
        proj_coords.z < 0.0 || proj_coords.z > 1.0) {
        return 1.0;
    }

    let radius = i32(clamp(shadow_data.metadata.z, 0.0, SHADOW_MAX_FILTER_RADIUS));
    // Square maps: one side is the size in both axes.
    let map_size = f32(textureDimensions(shadow_map).x);
    let plane_grad = shadow_plane_gradient(m, normal, map_size);
    let z_ref = proj_coords.z - bias;
    if (shadow_data.pcss.x > 0.0) {
        let light_idx = select(0u, 1u, layer >= SUN_CASCADES);
        let cascade = layer - first_layer(light_idx);
        return shadow_pcss(
            layer,
            proj_coords.xy,
            z_ref,
            plane_grad,
            map_size,
            shadow_data.texel_world[light_idx][cascade],
            shadow_data.depth_range[light_idx][cascade]
        );
    }
    return shadow_pcf(layer, proj_coords.xy, z_ref, plane_grad, radius, map_size);
}

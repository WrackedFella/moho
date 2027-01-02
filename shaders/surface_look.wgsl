// Laying a repeating texture on a surface from world position alone.

// Share of the x, y and z projections for a surface with this normal.
fn look_weights(normal: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(0.0);
}

// Position on the texture plane of projection `axis` for world position `p`, in metres.
fn look_position(axis: u32, p: vec3<f32>) -> vec2<f32> {
    return vec2<f32>(0.0);
}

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

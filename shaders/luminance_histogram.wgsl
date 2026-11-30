// Luminance histogram of the HDR scene for auto-exposure. Each thread bins one texel's
// Rec. 709 luminance by log2 into a workgroup-local histogram, then the workgroup adds its
// bins to the frame's histogram. Bin 0 takes everything below the range (black included);
// bins 1..histogram_bins-1 split [histogram_min_log2, histogram_max_log2] evenly, the
// last one also taking everything above. The pipeline sets the overrides from the Rust
// constants in `moho_renderer/src/exposure.rs`, which maps bins back to luminance.

override histogram_bins: u32;
override histogram_min_log2: f32;
override histogram_max_log2: f32;

@group(0) @binding(0)
var hdr: texture_2d<f32>;

// Cleared by the renderer before each dispatch; holds `histogram_bins` counts.
@group(0) @binding(1)
var<storage, read_write> histogram: array<atomic<u32>>;

var<workgroup> local_bins: array<atomic<u32>, histogram_bins>;

fn luminance_bin(colour: vec3<f32>) -> u32 {
    let lum = dot(colour, vec3<f32>(0.2126, 0.7152, 0.0722));
    // Negated so NaN also lands in bin 0.
    if !(lum >= exp2(histogram_min_log2)) {
        return 0u;
    }
    let in_range = histogram_bins - 1u;
    let t = (log2(lum) - histogram_min_log2) / (histogram_max_log2 - histogram_min_log2);
    return 1u + u32(clamp(t * f32(in_range), 0.0, f32(in_range - 1u)));
}

@compute @workgroup_size(16, 16, 1)
fn cs_histogram(
    @builtin(global_invocation_id) global_id: vec3<u32>,
    @builtin(local_invocation_index) local_index: u32,
) {
    if local_index < histogram_bins {
        atomicStore(&local_bins[local_index], 0u);
    }
    workgroupBarrier();

    if all(global_id.xy < textureDimensions(hdr)) {
        let colour = textureLoad(hdr, global_id.xy, 0).rgb;
        atomicAdd(&local_bins[luminance_bin(colour)], 1u);
    }
    workgroupBarrier();

    if local_index < histogram_bins {
        let count = atomicLoad(&local_bins[local_index]);
        if count > 0u {
            atomicAdd(&histogram[local_index], count);
        }
    }
}

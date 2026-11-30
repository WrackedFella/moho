//! Generates `assets/dig.wav`, the placeholder cue for a pawn digging a block: a 0.12 s
//! falling thump (200 to 90 Hz) with a little noise, 22.05 kHz mono 16-bit.
//!
//! Built from arithmetic alone; nothing third-party is used or derived from. Regenerate with
//! `cargo run -p flagstone --example make_dig`. The output is deterministic.

use std::f32::consts::TAU;

const SAMPLE_RATE: u32 = 22_050;
const SECONDS: f32 = 0.12;

fn samples() -> Vec<i16> {
    let count = (SAMPLE_RATE as f32 * SECONDS) as usize;
    let mut phase = 0.0_f32;
    let mut noise_state = 12_345_u32;
    (0..count)
        .map(|i| {
            let t = i as f32 / count as f32;
            phase += TAU * (200.0 - 110.0 * t) / SAMPLE_RATE as f32;
            noise_state = noise_state
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let noise = (noise_state >> 16) as f32 / 32_768.0 - 1.0;
            let envelope = (1.0 - t).powi(3) * (t / 0.02).min(1.0);
            let value = (phase.sin() * 0.8 + noise * 0.2) * envelope * 0.6;
            (value * 32_767.0) as i16
        })
        .collect()
}

fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/dig.wav");
    std::fs::write(&path, wav(&samples())).expect("assets/dig.wav is writable");
}

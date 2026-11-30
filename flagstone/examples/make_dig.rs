//! Generates `flagstone/assets/dig.wav` from arithmetic alone (standard library only).
//!
//! Run: `cargo run -p flagstone --example make_dig -- flagstone/assets/dig.wav`

use std::f64::consts::TAU;

const RATE: u32 = 22_050;
const LENGTH: f64 = 0.12;
const FADE_IN: f64 = 0.005;
const PEAK: f64 = 0.3;

/// A short dig cue: a falling sine thud (320 to 150 Hz) that dies away over its length.
fn samples() -> Vec<i16> {
    let count = (f64::from(RATE) * LENGTH) as usize;
    let mut phase = 0.0_f64;
    (0..count)
        .map(|n| {
            let t = n as f64 / f64::from(RATE);
            let frequency = 320.0 - 170.0 * (t / LENGTH);
            phase += TAU * frequency / f64::from(RATE);
            let envelope = (t / FADE_IN).min(1.0) * (1.0 - t / LENGTH);
            (phase.sin() * envelope * PEAK * f64::from(i16::MAX)) as i16
        })
        .collect()
}

/// The samples as a mono, 16-bit PCM WAV file.
fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

fn main() -> std::io::Result<()> {
    let target = std::env::args()
        .nth(1)
        .expect("usage: make_dig <path to write dig.wav to>");
    std::fs::write(target, wav(&samples()))
}

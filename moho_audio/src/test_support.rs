//! Test doubles and fixtures for the audio system: a recording [`AudioOutput`] and an
//! in-memory WAV builder, so no test needs a sound device or a file under `assets/`.

use crate::error::{AudioError, AudioResult};
use crate::output::{AudioOutput, Heard, LongPlayback, Playback};
use crate::reverb::Reverb;
use crate::spatial::StereoGain;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Sample rate of every WAV built by [`wav_bytes`].
pub const WAV_SAMPLE_RATE: u32 = 44_100;

/// What the system did with one started voice.
#[derive(Debug, Clone, PartialEq)]
pub struct VoiceRecord {
    pub path: String,
    pub bytes: Vec<u8>,
    pub volume: f32,
    pub looped: bool,
    pub pan: Option<StereoGain>,
    pub low_pass_hz: Option<f32>,
    pub echoes: bool,
    pub stopped: bool,
    pub detached: bool,
}

/// One layer of a recorded long sound.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerRecord {
    pub path: String,
    pub bytes: Vec<u8>,
    pub volume: f32,
}

/// What the system did with one started long sound.
#[derive(Debug, Clone, PartialEq)]
pub struct LongRecord {
    pub layers: Vec<LayerRecord>,
    pub looped: bool,
    /// How it is heard now; `None` when unheard or stopped.
    pub heard: Option<Heard>,
    /// Whether the system let go of the voice.
    pub dropped: bool,
    /// Whether the test declared the sound over.
    pub ended: bool,
}

/// The handle to a recorded long sound: its index in the record. Dropping it is recorded.
#[derive(Debug)]
pub struct RecordedLong {
    index: usize,
    longs: Rc<RefCell<Vec<LongRecord>>>,
}

impl Drop for RecordedLong {
    fn drop(&mut self) {
        self.longs.borrow_mut()[self.index].dropped = true;
    }
}

/// An [`AudioOutput`] that plays nothing and records every call.
///
/// Clones share one record, so a test keeps a clone as its inspection handle after
/// moving the other into the system under test. A voice is its index in the record.
#[derive(Debug, Clone, Default)]
pub struct RecordingOutput {
    voices: Rc<RefCell<Vec<VoiceRecord>>>,
    places: Rc<RefCell<Vec<Option<Reverb>>>>,
    longs: Rc<RefCell<Vec<LongRecord>>>,
    refuse_hearing: Rc<Cell<bool>>,
}

impl RecordingOutput {
    /// Snapshot of every voice started so far, in start order.
    pub fn voices(&self) -> Vec<VoiceRecord> {
        self.voices.borrow().clone()
    }

    /// Snapshot of every long sound started so far, in start order.
    pub fn longs(&self) -> Vec<LongRecord> {
        self.longs.borrow().clone()
    }

    /// Declares long sound `index` over, as its files running out would.
    pub fn end_long(&self, index: usize) {
        self.longs.borrow_mut()[index].ended = true;
    }

    /// Makes the next [`AudioOutput::set_heard`] that would play the sound fail, once.
    pub fn refuse_next_hearing(&self) {
        self.refuse_hearing.set(true);
    }

    /// Every place passed to [`AudioOutput::set_reverb`], in call order.
    pub fn places(&self) -> Vec<Option<Reverb>> {
        self.places.borrow().clone()
    }
}

impl AudioOutput for RecordingOutput {
    type Voice = usize;
    type LongVoice = RecordedLong;

    fn start_long(&mut self, playback: LongPlayback) -> AudioResult<RecordedLong> {
        let mut longs = self.longs.borrow_mut();
        longs.push(LongRecord {
            layers: playback
                .layers
                .into_iter()
                .map(|layer| LayerRecord {
                    path: layer.path,
                    bytes: layer.bytes,
                    volume: layer.volume,
                })
                .collect(),
            looped: playback.looped,
            heard: playback.heard,
            dropped: false,
            ended: false,
        });
        Ok(RecordedLong {
            index: longs.len() - 1,
            longs: Rc::clone(&self.longs),
        })
    }

    fn set_heard(&mut self, voice: &mut RecordedLong, heard: Option<Heard>) -> AudioResult<()> {
        if heard.is_some() && self.refuse_hearing.replace(false) {
            return Err(AudioError::PlaybackFailed(
                "the recording output refuses".to_owned(),
            ));
        }
        self.longs.borrow_mut()[voice.index].heard = heard;
        Ok(())
    }

    fn set_layer_volume(&mut self, voice: &mut RecordedLong, layer: usize, volume: f32) {
        self.longs.borrow_mut()[voice.index].layers[layer].volume = volume;
    }

    fn has_ended(&self, voice: &RecordedLong) -> bool {
        self.longs.borrow()[voice.index].ended
    }

    fn start(&mut self, playback: Playback) -> AudioResult<usize> {
        let mut voices = self.voices.borrow_mut();
        voices.push(VoiceRecord {
            path: playback.path,
            bytes: playback.bytes,
            volume: playback.volume,
            looped: playback.looped,
            pan: playback.pan,
            low_pass_hz: playback.low_pass_hz,
            echoes: playback.echoes,
            stopped: false,
            detached: false,
        });
        Ok(voices.len() - 1)
    }

    fn set_volume(&mut self, voice: &mut usize, volume: f32) {
        self.voices.borrow_mut()[*voice].volume = volume;
    }

    fn stop(&mut self, voice: usize) {
        self.voices.borrow_mut()[voice].stopped = true;
    }

    fn detach(&mut self, voice: usize) {
        self.voices.borrow_mut()[voice].detached = true;
    }

    fn set_reverb(&mut self, reverb: Option<Reverb>) {
        self.places.borrow_mut().push(reverb);
    }
}

/// A mono 16-bit PCM WAV of `samples` samples, every one equal to `amplitude`.
pub fn wav_bytes(samples: u32, amplitude: i16) -> Vec<u8> {
    pcm_wav(1, &vec![amplitude; samples as usize])
}

/// A mono 16-bit PCM WAV holding exactly `samples`.
pub fn wav_from_samples(samples: &[i16]) -> Vec<u8> {
    pcm_wav(1, samples)
}

/// A stereo 16-bit PCM WAV of `frames` frames, every frame `(left, right)`.
pub fn stereo_wav_bytes(frames: u32, left: i16, right: i16) -> Vec<u8> {
    let samples: Vec<i16> = (0..frames).flat_map(|_| [left, right]).collect();
    pcm_wav(2, &samples)
}

/// A mono 16-bit PCM WAV of `frames` samples of a sine at `hz`, peaking at `amplitude`.
pub fn tone_wav_bytes(frames: u32, hz: f32, amplitude: i16) -> Vec<u8> {
    let samples: Vec<i16> = (0..frames).map(|n| sine(n, hz, amplitude)).collect();
    pcm_wav(1, &samples)
}

/// A stereo 16-bit PCM WAV of `frames` frames with a sine at `hz` in the left channel and
/// silence in the right.
pub fn left_tone_wav_bytes(frames: u32, hz: f32, amplitude: i16) -> Vec<u8> {
    let samples: Vec<i16> = (0..frames)
        .flat_map(|n| [sine(n, hz, amplitude), 0])
        .collect();
    pcm_wav(2, &samples)
}

fn sine(frame: u32, hz: f32, amplitude: i16) -> i16 {
    let phase = std::f32::consts::TAU * hz * frame as f32 / WAV_SAMPLE_RATE as f32;
    (phase.sin() * f32::from(amplitude)).round() as i16
}

/// A 16-bit PCM WAV at [`WAV_SAMPLE_RATE`] of interleaved `samples` in `channels` channels.
fn pcm_wav(channels: u16, samples: &[i16]) -> Vec<u8> {
    const BITS: u16 = 16;
    let block_align = channels * BITS / 8;
    let data_len = u32::try_from(samples.len() * 2).expect("a fixture is far under 4 GiB");

    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&WAV_SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(WAV_SAMPLE_RATE * u32::from(block_align)).to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&BITS.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// A mono 16-bit 44.1 kHz FLAC of `samples` samples (1 to 65 535), every one equal to
/// `amplitude`: a `STREAMINFO` block and one constant-subframe frame.
pub fn flac_bytes(samples: u32, amplitude: i16) -> Vec<u8> {
    const STREAMINFO_LEN: u32 = 34;
    const BITS_PER_SAMPLE: u64 = 16;
    let block_size = u16::try_from(samples).expect("a FLAC frame here holds under 65 536 samples");

    let mut flac = Vec::new();
    flac.extend_from_slice(b"fLaC");
    // Last metadata block, type 0 (STREAMINFO), 24-bit length.
    flac.push(0x80);
    flac.extend_from_slice(&STREAMINFO_LEN.to_be_bytes()[1..]);
    flac.extend_from_slice(&block_size.to_be_bytes());
    flac.extend_from_slice(&block_size.to_be_bytes());
    // Frame sizes unknown.
    flac.extend_from_slice(&[0; 6]);
    // Sample rate (20 bits), channels minus one (3), bits minus one (5), total samples (36).
    let packed =
        (u64::from(WAV_SAMPLE_RATE) << 44) | ((BITS_PER_SAMPLE - 1) << 36) | u64::from(samples);
    flac.extend_from_slice(&packed.to_be_bytes());
    // MD5 of the audio: unknown.
    flac.extend_from_slice(&[0; 16]);

    let frame_start = flac.len();
    // Sync, fixed block size; 16-bit block size at the end; 44.1 kHz; mono; 16 bits.
    flac.extend_from_slice(&[0xFF, 0xF8, 0x79, 0x08]);
    // Frame number 0, then the block size minus one.
    flac.push(0x00);
    flac.extend_from_slice(&(block_size - 1).to_be_bytes());
    flac.push(crc8(&flac[frame_start..]));
    // Constant subframe, then its one sample.
    flac.push(0x00);
    flac.extend_from_slice(&amplitude.to_be_bytes());
    let crc = crc16(&flac[frame_start..]);
    flac.extend_from_slice(&crc.to_be_bytes());
    flac
}

/// FLAC's frame header checksum: CRC-8, polynomial 0x07.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |mut crc, byte| {
        crc ^= byte;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// FLAC's frame checksum: CRC-16, polynomial 0x8005.
fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0u16, |mut crc, byte| {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// Asserts two volumes agree within f32 rounding.
#[track_caller]
pub fn assert_volume_eq(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-5,
        "volume {actual} != expected {expected}"
    );
}

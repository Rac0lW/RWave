use crate::asr::SAMPLE_RATE;
use anyhow::{Context, Result};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

/// Resamples a whole mono clip to 16 kHz.
pub fn to_16k(audio: Vec<f32>, rate: u32) -> Result<Vec<f32>> {
    convert(audio, rate, SAMPLE_RATE)
}

/// Resamples a whole mono clip.
pub fn convert(audio: Vec<f32>, from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to || audio.is_empty() {
        return Ok(audio);
    }
    let mut resampler = Fft::<f32>::new(from as usize, to as usize, 1024, 1, FixedSync::Input)
        .with_context(|| format!("cannot resample from {from} Hz to {to} Hz"))?;
    let frames = audio.len();
    let input = InterleavedSlice::new(&audio, 1, frames)?;
    let output = resampler.process_all(&input, frames, None)?;
    Ok(output.take_data())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_length_pitch_and_level() {
        for rate in [8_000u32, 44_100, 48_000] {
            let tone: Vec<f32> = (0..rate)
                .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5)
                .collect();
            let out = to_16k(tone, rate).unwrap();
            assert!(out.len().abs_diff(16_000) <= 1, "{rate}: {}", out.len());
            let crossings = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!(crossings.abs_diff(440) <= 2, "{rate}: {crossings}");
            let peak = out[4000..12000].iter().fold(0f32, |m, s| m.max(s.abs()));
            assert!((peak - 0.5).abs() < 0.02, "{rate}: {peak}");
        }
    }
}

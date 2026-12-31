use super::{downmix, resample};
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::path::Path;
use std::time::Duration;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Decodes an audio file to 16 kHz mono.
pub fn load_16k_mono(path: &Path) -> Result<Vec<f32>> {
    let (audio, rate) =
        decode_mono(path, None).with_context(|| format!("cannot decode {}", path.display()))?;
    resample::to_16k(audio, rate)
}

/// Decodes an audio file to mono at its own sample rate, which is returned too. Reading stops at
/// `limit`.
pub fn decode_mono(path: &Path, limit: Option<Duration>) -> Result<(Vec<f32>, u32)> {
    let source = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe().probe(
        &hint,
        source,
        FormatOptions::default(),
        MetadataOptions::default(),
    )?;
    let track = format
        .default_track(TrackType::Audio)
        .context("no audio track")?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .context("the audio track has no codec information")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .context("unsupported audio codec")?;

    let mut mono = Vec::new();
    let mut rate = None;
    let mut interleaved = Vec::<f32>::new();
    let mut damaged = 0usize;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(e) if !mono.is_empty() => {
                tracing::warn!("file ends early: {e}");
                break;
            }
            Err(e) => return Err(e.into()),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            Err(Error::DecodeError(_)) => {
                damaged += 1;
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let spec = buffer.spec();
        if *rate.get_or_insert(spec.rate()) != spec.rate() {
            bail!("the sample rate changes inside the file");
        }
        buffer.copy_to_vec_interleaved(&mut interleaved);
        mono.extend(downmix(&interleaved, spec.channels().count()));
        if let Some(limit) = limit {
            let max = (limit.as_secs_f64() * f64::from(spec.rate())) as usize;
            if mono.len() >= max {
                mono.truncate(max);
                break;
            }
        }
    }
    if damaged > 0 {
        tracing::warn!("skipped {damaged} damaged audio packets");
    }
    Ok((mono, rate.context("the file contains no audio")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_wav_becomes_16k_mono() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..48_000 {
            w.write_sample(16384i16).unwrap();
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        let audio = load_16k_mono(&path).unwrap();
        assert!(audio.len().abs_diff(16_000) <= 1);
        assert!((audio[8000] - 0.25).abs() < 0.01, "{}", audio[8000]);
    }

    #[test]
    fn garbage_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp3");
        std::fs::write(&path, b"not audio at all").unwrap();
        assert!(load_16k_mono(&path).is_err());
    }
}

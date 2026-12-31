use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::f32::consts::TAU;
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cue {
    Start,
    Stop,
    Cancel,
}

/// (start Hz, end Hz, ms, level) of each consecutive tone.
type Tone = (f32, f32, u32, f32);

impl Cue {
    fn tones(self) -> &'static [Tone] {
        match self {
            Self::Start => &[(660.0, 660.0, 35, 0.22), (990.0, 990.0, 55, 0.22)],
            Self::Stop => &[(740.0, 494.0, 80, 0.16)],
            Self::Cancel => &[(330.0, 330.0, 55, 0.2), (247.0, 247.0, 75, 0.2)],
        }
    }
}

/// Renders a cue as mono samples. Every tone fades in and out, so there are no clicks.
fn synthesize(cue: Cue, rate: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for &(from, to, ms, level) in cue.tones() {
        let n = (rate * ms / 1000) as usize;
        let mut phase = 0.0f32;
        for i in 0..n {
            let t = i as f32 / n as f32;
            phase = (phase + (from + (to - from) * t) / rate as f32).fract();
            let envelope = (t / 0.08).min(1.0) * (1.0 - t).powf(1.5);
            let body = (phase * TAU).sin() + 0.25 * (phase * 2.0 * TAU).sin();
            out.push(body * envelope * level);
        }
    }
    out
}

/// Plays a cue on the default output and returns when it has been heard. A cue is never worth
/// losing a recording over, so failures are only logged.
pub fn play(cue: Cue) {
    if let Err(e) = try_play(cue) {
        tracing::warn!("cannot play the {cue:?} sound: {e:#}");
    }
}

fn try_play(cue: Cue) -> Result<()> {
    let device = cpal::default_host()
        .default_output_device()
        .context("no output device")?;
    let config = device.default_output_config()?;
    let samples = synthesize(cue, config.sample_rate());
    let length = Duration::from_secs_f32(samples.len() as f32 / config.sample_rate() as f32);
    let (sender, finished) = mpsc::channel();
    let build = match config.sample_format() {
        SampleFormat::F32 => build_stream::<f32>,
        SampleFormat::I16 => build_stream::<i16>,
        SampleFormat::I32 => build_stream::<i32>,
        other => bail!("unsupported output format {other}"),
    };
    let stream = build(&device, config.config(), samples, sender)?;
    stream.play()?;
    finished
        .recv_timeout(length + Duration::from_secs(1))
        .context("the output device did not play it")?;
    Ok(())
}

/// The stream reports on `finished` once the device has had time to play the last sample.
fn build_stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    samples: Vec<f32>,
    finished: mpsc::Sender<()>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    let mut samples = samples.into_iter();
    let mut silent_frames_left = None;
    device.build_output_stream::<T, _, _>(
        config,
        move |data, info| {
            let ended = samples.len() == 0;
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(samples.next().unwrap_or(0.0)));
            }
            if ended {
                let frames = data.len() / channels;
                let left = silent_frames_left.get_or_insert_with(|| {
                    let time = info.timestamp();
                    let latency = time
                        .playback
                        .checked_duration_since(time.callback)
                        .unwrap_or_default()
                        .min(Duration::from_millis(300));
                    (latency.as_secs_f32() * config.sample_rate as f32) as usize
                });
                *left = left.saturating_sub(frames);
                if *left == 0 {
                    let _ = finished.send(());
                }
            }
        },
        |e| tracing::debug!("cue output: {e}"),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues_are_short_quiet_and_click_free() {
        for (cue, ms) in [(Cue::Start, 90), (Cue::Stop, 80), (Cue::Cancel, 130)] {
            let s = synthesize(cue, 48_000);
            assert!(s.len().abs_diff(48 * ms) <= 2, "{cue:?}: {}", s.len());
            let peak = s.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!((0.05..0.4).contains(&peak), "{cue:?}: {peak}");
            assert!(s[0].abs() < 0.01 && s[s.len() - 1].abs() < 0.01);
            let jump = s.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(jump < 0.06, "{cue:?}: {jump}");
        }
    }
}

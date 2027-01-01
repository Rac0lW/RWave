use super::{downmix, resample};
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, FromSample, InterfaceType, Sample, SampleFormat, SizedSample, Stream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

/// Audio the ring buffer can hold while the collector thread is not scheduled.
const RING_SECONDS: usize = 2;
pub const COLLECT_INTERVAL: Duration = Duration::from_millis(10);

pub fn device_name(device: &Device) -> String {
    match device.description() {
        Ok(d) => d.name().to_owned(),
        Err(_) => "unknown device".into(),
    }
}

fn interface(device: &Device) -> InterfaceType {
    device
        .description()
        .map_or(InterfaceType::Unknown, |d| d.interface_type())
}

/// Resolves `audio.input_device`. `auto` is the system default unless that is a Bluetooth headset
/// and a built-in mic exists: opening a headset mic drops its playback to phone quality.
pub fn select_input(wanted: &str) -> Result<Device> {
    let host = cpal::default_host();
    let default = || {
        host.default_input_device()
            .context("no default input device")
    };
    match wanted {
        "default" => default(),
        "auto" | "" => {
            let device = default()?;
            if interface(&device) != InterfaceType::Bluetooth {
                return Ok(device);
            }
            let built_in = host
                .input_devices()?
                .find(|d| interface(d) == InterfaceType::BuiltIn);
            Ok(built_in.unwrap_or(device))
        }
        name => {
            let devices: Vec<Device> = host.input_devices()?.collect();
            let names: Vec<String> = devices.iter().map(device_name).collect();
            let wanted = name.to_lowercase();
            let index = names
                .iter()
                .position(|n| n.to_lowercase() == wanted)
                .or_else(|| {
                    names
                        .iter()
                        .position(|n| n.to_lowercase().contains(&wanted))
                });
            match index {
                Some(i) => Ok(devices.into_iter().nth(i).expect("index is in range")),
                None => bail!(
                    "no input device named `{name}` (found: {})",
                    names.join(", ")
                ),
            }
        }
    }
}

/// Empties the ring buffer, into `audio` unless muted.
fn drain(ring: &mut rtrb::Consumer<f32>, audio: &mut Vec<f32>, muted: &AtomicBool) {
    while let Ok(sample) = ring.pop() {
        if !muted.load(Ordering::Acquire) {
            audio.push(sample);
        }
    }
}

/// A running microphone recording.
pub struct Capture {
    stream: Stream,
    done: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    dropped: Arc<AtomicUsize>,
    collector: JoinHandle<Vec<f32>>,
    rate: u32,
}

impl Capture {
    pub fn start(input_device: &str) -> Result<Self> {
        let device = select_input(input_device)?;
        let name = device_name(&device);
        let config = device
            .default_input_config()
            .with_context(|| format!("reading the format of `{name}`"))?;
        tracing::debug!("recording from `{name}` ({config:?})");
        let rate = config.sample_rate();
        let (producer, mut consumer) = rtrb::RingBuffer::new(rate as usize * RING_SECONDS);
        let dropped = Arc::new(AtomicUsize::new(0));
        let format = config.sample_format();
        let build = match format {
            SampleFormat::F32 => build_stream::<f32>,
            SampleFormat::I16 => build_stream::<i16>,
            SampleFormat::I32 => build_stream::<i32>,
            SampleFormat::U16 => build_stream::<u16>,
            other => bail!("`{name}` uses unsupported sample format {other}"),
        };
        let stream = build(&device, config.config(), producer, dropped.clone())
            .with_context(|| format!("opening `{name}`"))?;

        let done = Arc::new(AtomicBool::new(false));
        let finished = done.clone();
        let muted = Arc::new(AtomicBool::new(false));
        let discard = muted.clone();
        let collector = std::thread::spawn(move || {
            let mut audio = Vec::with_capacity(rate as usize * 30);
            loop {
                let last_round = finished.load(Ordering::Acquire);
                drain(&mut consumer, &mut audio, &discard);
                if last_round {
                    return audio;
                }
                std::thread::sleep(COLLECT_INTERVAL);
            }
        });
        let capture = Self {
            stream,
            done,
            muted,
            dropped,
            collector,
            rate,
        };
        if let Err(e) = capture.stream.play() {
            capture.close();
            return Err(e).with_context(|| format!("starting `{name}`"));
        }
        Ok(capture)
    }

    /// While muted, the microphone keeps running but what it hears is thrown away. Up to
    /// `COLLECT_INTERVAL` of audio from before the call is treated like audio after it.
    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Release);
    }

    /// Stops the microphone and returns what it heard at the device's rate.
    fn close(self) -> (Vec<f32>, u32) {
        drop(self.stream);
        self.done.store(true, Ordering::Release);
        let audio = self.collector.join().expect("collector does not panic");
        let dropped = self.dropped.load(Ordering::Relaxed);
        if dropped > 0 {
            tracing::warn!("{dropped} microphone samples were lost (system overloaded)");
        }
        (audio, self.rate)
    }

    pub fn finish(self) -> RawClip {
        let (audio, rate) = self.close();
        RawClip { audio, rate }
    }
}

/// Mono audio at the microphone's own rate. Resampling waits until the output volume is back.
pub struct RawClip {
    audio: Vec<f32>,
    rate: u32,
}

impl RawClip {
    /// macOS delivers pure zeros, not an error, when microphone access is denied.
    pub fn is_digital_silence(&self) -> bool {
        self.audio.iter().all(|s| *s == 0.0)
    }

    pub fn into_16k(self) -> Result<Vec<f32>> {
        resample::to_16k(self.audio, self.rate)
    }
}

fn build_stream<T>(
    device: &Device,
    config: cpal::StreamConfig,
    mut ring: rtrb::Producer<f32>,
    dropped: Arc<AtomicUsize>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let mut frame = Vec::with_capacity(channels);
    device.build_input_stream::<T, _, _>(
        config,
        move |data, _| {
            for samples in data.chunks_exact(channels) {
                frame.clear();
                frame.extend(samples.iter().map(|s| f32::from_sample(*s)));
                for mono in downmix(&frame, channels) {
                    if ring.push(mono).is_err() {
                        dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        },
        |e| tracing::warn!("microphone: {e}"),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn muted_audio_is_discarded_without_filling_the_ring() {
        let (mut producer, mut consumer) = rtrb::RingBuffer::new(2);
        let mut audio = Vec::new();
        let muted = AtomicBool::new(false);
        for (sample, mute) in [(1.0, false), (2.0, true), (3.0, true), (4.0, false)] {
            muted.store(mute, Ordering::Release);
            producer.push(sample).unwrap();
            producer.push(sample).unwrap();
            drain(&mut consumer, &mut audio, &muted);
        }
        assert_eq!(audio, [1.0, 1.0, 4.0, 4.0]);
    }
}

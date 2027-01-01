use super::{decode, resample};
use crate::config::AudioConfig;
use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

const SYSTEM_SOUNDS: &str = "/System/Library/Sounds";
/// Dictation waits for its cues, so longer sounds are cut off.
pub const MAX_LENGTH: Duration = Duration::from_secs(3);
/// 60 dB below full scale.
const INAUDIBLE: f32 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Cue {
    Start,
    Stop,
    Cancel,
    /// Translation was switched during a recording.
    Translate,
}

/// (start Hz, end Hz, ms, level) of each consecutive tone.
type Tone = (f32, f32, u32, f32);

/// The built-in sound for switching translation off. `Cue::Translate` is the one for on.
const TRANSLATE_OFF: &[Tone] = &[(1047.0, 784.0, 70, 0.18)];

impl Cue {
    pub const ALL: [Self; 4] = [Self::Start, Self::Stop, Self::Cancel, Self::Translate];

    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Cancel => "cancel",
            Self::Translate => "translate",
        }
    }

    pub fn config_key(self) -> String {
        format!("audio.{}_cue", self.name())
    }

    /// What the config says to play.
    pub fn configured(self, config: &AudioConfig) -> &str {
        match self {
            Self::Start => &config.start_cue,
            Self::Stop => &config.stop_cue,
            Self::Cancel => &config.cancel_cue,
            Self::Translate => &config.translate_cue,
        }
    }

    fn tones(self) -> &'static [Tone] {
        match self {
            Self::Start => &[(660.0, 660.0, 35, 0.22), (990.0, 990.0, 55, 0.22)],
            Self::Stop => &[(740.0, 494.0, 80, 0.16)],
            Self::Cancel => &[(330.0, 330.0, 55, 0.2), (247.0, 247.0, 75, 0.2)],
            Self::Translate => &[(880.0, 880.0, 35, 0.22), (1320.0, 1320.0, 55, 0.22)],
        }
    }
}

/// A sound that comes with macOS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemSound {
    pub name: String,
    pub path: PathBuf,
}

/// All macOS system sounds in alphabetical order.
pub fn system_sounds() -> Vec<SystemSound> {
    let Ok(entries) = std::fs::read_dir(SYSTEM_SOUNDS) else {
        return Vec::new();
    };
    let mut sounds: Vec<_> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let is_aiff = path.extension()?.eq_ignore_ascii_case("aiff");
            let name = path.file_stem()?.to_str()?.to_owned();
            is_aiff.then_some(SystemSound { name, path })
        })
        .collect();
    sounds.sort_by(|a, b| a.name.cmp(&b.name));
    sounds
}

/// What to play for a cue, as written in the config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CueSpec {
    /// The built-in sound of each cue.
    Default,
    Silent,
    System(SystemSound),
    /// An audio file, as the user wrote it.
    File(String),
}

impl CueSpec {
    /// Fails for names that are neither a system sound nor an existing file.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("default") {
            return Ok(Self::Default);
        }
        if ["none", "off"].iter().any(|s| text.eq_ignore_ascii_case(s)) {
            return Ok(Self::Silent);
        }
        let system = system_sounds()
            .into_iter()
            .find(|s| s.name.eq_ignore_ascii_case(text));
        if let Some(sound) = system {
            return Ok(Self::System(sound));
        }
        let path = expand_home(text);
        // Opening a pipe or a device could block forever.
        if path.is_file() {
            return Ok(Self::File(text.to_owned()));
        }
        if path.exists() {
            bail!("`{text}` is not a regular file");
        }
        bail!("`{text}` is neither a system sound nor an existing audio file");
    }

    /// The spelling to store. The service has another working directory, so paths are absolute.
    pub fn to_config(&self) -> Result<String> {
        Ok(match self {
            Self::Default => "default".into(),
            Self::Silent => "none".into(),
            Self::System(sound) => sound.name.clone(),
            Self::File(text) if text.starts_with("~/") => text.clone(),
            Self::File(text) => std::path::absolute(text)?
                .into_os_string()
                .into_string()
                .map_err(|path| anyhow::anyhow!("{} is not valid UTF-8", path.display()))?,
        })
    }

    /// Renders the sound as mono samples. `tones` are the built-in sound.
    fn render(&self, tones: &[Tone], rate: u32) -> Result<Vec<f32>> {
        match self {
            Self::Default => Ok(synthesize(tones, rate)),
            Self::Silent => Ok(Vec::new()),
            Self::System(sound) => load(&sound.path, rate),
            Self::File(text) => load(&expand_home(text), rate),
        }
    }
}

fn expand_home(text: &str) -> PathBuf {
    match text.strip_prefix("~/") {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => text.into(),
    }
}

/// Reads what is heard of a sound file. Many files, `Pop` among them, end in a second of silence
/// that dictation would wait for.
fn read(path: &Path) -> Result<(Vec<f32>, u32)> {
    let (mut audio, rate) = decode::decode_mono(path, Some(MAX_LENGTH))
        .with_context(|| format!("cannot decode {}", path.display()))?;
    if audio.is_empty() {
        bail!("{} contains no audio", path.display());
    }
    let heard = audio.iter().rposition(|s| s.abs() > INAUDIBLE);
    audio.truncate(heard.map_or(0, |last| last + 1));
    Ok((audio, rate))
}

fn load(path: &Path, rate: u32) -> Result<Vec<f32>> {
    let (audio, from) = read(path)?;
    let mut samples = resample::convert(audio, from, rate)
        .with_context(|| format!("cannot play {}", path.display()))?;
    samples.truncate((MAX_LENGTH.as_secs_f64() * f64::from(rate)) as usize);
    Ok(samples)
}

/// Fails if the sound cannot be rendered.
pub fn check(spec: &CueSpec) -> Result<()> {
    spec.render(Cue::Start.tones(), 48_000).map(drop)
}

/// How long the sound of a file plays as a cue.
pub fn length(path: &Path) -> Result<Duration> {
    let (audio, rate) = read(path)?;
    Ok(Duration::from_secs_f64(
        audio.len() as f64 / f64::from(rate.max(1)),
    ))
}

fn scale(samples: &mut [f32], volume: f32) {
    for s in samples {
        *s = (*s * volume).clamp(-1.0, 1.0);
    }
}

/// The samples of a configured cue. `tones` replace a sound that cannot be used.
fn render_configured(cue: Cue, tones: &[Tone], config: &AudioConfig, rate: u32) -> Vec<f32> {
    let mut samples = CueSpec::parse(cue.configured(config))
        .and_then(|spec| spec.render(tones, rate))
        .unwrap_or_else(|e| {
            tracing::warn!("using the default {} cue: {e:#}", cue.name());
            synthesize(tones, rate)
        });
    scale(&mut samples, config.cue_volume);
    samples
}

/// Renders tones as mono samples. Every tone fades in and out, so there are no clicks.
fn synthesize(tones: &[Tone], rate: u32) -> Vec<f32> {
    let mut out = Vec::new();
    for &(from, to, ms, level) in tones {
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

/// Plays the configured sound of a cue, if cues are on, and returns when it has been heard. A cue
/// is never worth losing a recording over, so failures are only logged.
pub fn play_configured(cue: Cue, config: &AudioConfig) {
    play_or_log(cue, cue.tones(), config);
}

/// Like `play_configured` for `Cue::Translate`, but the built-in sound tells on from off.
pub fn play_translate(on: bool, config: &AudioConfig) {
    play_or_log(Cue::Translate, translate_tones(on), config);
}

fn translate_tones(on: bool) -> &'static [Tone] {
    if on {
        Cue::Translate.tones()
    } else {
        TRANSLATE_OFF
    }
}

/// Whether the config silences a cue. An unusable sound does not, as the built-in one replaces it.
pub fn is_silent(cue: Cue, config: &AudioConfig) -> bool {
    !config.cue_sounds
        || config.cue_volume == 0.0
        || matches!(CueSpec::parse(cue.configured(config)), Ok(CueSpec::Silent))
}

fn play_or_log(cue: Cue, tones: &[Tone], config: &AudioConfig) {
    if is_silent(cue, config) {
        return;
    }
    if let Err(e) = play(|rate| Ok(render_configured(cue, tones, config, rate))) {
        tracing::warn!("cannot play the {} cue: {e:#}", cue.name());
    }
}

/// Plays a sound the way `cue` would and reports any failure.
pub fn play_spec(spec: &CueSpec, cue: Cue, volume: f32) -> Result<()> {
    play(|rate| {
        let mut samples = spec.render(cue.tones(), rate)?;
        scale(&mut samples, volume);
        Ok(samples)
    })
}

/// Plays what `render` returns for the sample rate of the default output.
fn play(render: impl FnOnce(u32) -> Result<Vec<f32>>) -> Result<()> {
    let device = cpal::default_host()
        .default_output_device()
        .context("no output device")?;
    let config = device.default_output_config()?;
    let samples = render(config.sample_rate())?;
    if samples.is_empty() {
        return Ok(());
    }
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

    fn wav(path: &Path, rate: u32, seconds: f32, level: f32) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(path, spec).unwrap();
        for _ in 0..(rate as f32 * seconds) as usize {
            w.write_sample((level * 32767.0) as i16).unwrap();
        }
        w.finalize().unwrap();
    }

    fn with_start_cue(spec: &str, volume: f32) -> AudioConfig {
        AudioConfig {
            start_cue: spec.into(),
            cue_volume: volume,
            ..AudioConfig::default()
        }
    }

    #[test]
    fn every_system_sound_can_be_played() {
        let sounds = system_sounds();
        assert!(sounds.iter().any(|s| s.name == "Pop"));
        assert!(sounds.is_sorted_by_key(|s| &s.name));
        for sound in sounds {
            let lower = CueSpec::parse(&sound.name.to_lowercase()).unwrap();
            assert_eq!(lower, CueSpec::System(sound.clone()));
            assert_eq!(lower.to_config().unwrap(), sound.name);
            let samples = lower.render(Cue::Start.tones(), 48_000).unwrap();
            assert!(samples.len() <= 3 * 48_000, "{}", sound.name);
            assert!(samples.iter().any(|s| s.abs() > 0.01), "{}", sound.name);
        }
    }

    #[test]
    fn keywords_ignore_case() {
        for text in ["default", "DEFAULT", " Default "] {
            assert_eq!(CueSpec::parse(text).unwrap(), CueSpec::Default);
        }
        for text in ["none", "Off", "NONE"] {
            assert_eq!(CueSpec::parse(text).unwrap(), CueSpec::Silent);
        }
        assert!(
            render_configured(
                Cue::Start,
                Cue::Start.tones(),
                &with_start_cue("off", 1.0),
                48_000
            )
            .is_empty()
        );
    }

    #[test]
    fn unusable_specs_are_refused() {
        for text in ["", "NoSuchSound", "/no/such/file.wav", "/tmp", "/dev/zero"] {
            assert!(CueSpec::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn stored_paths_do_not_depend_on_the_working_directory() {
        let stored = CueSpec::parse("Cargo.toml").unwrap().to_config().unwrap();
        assert!(stored.ends_with("/Cargo.toml") && stored.starts_with('/'));
        let home = CueSpec::File("~/a.wav".into());
        assert_eq!(home.to_config().unwrap(), "~/a.wav");
        assert!(expand_home("~/a.wav").is_absolute());
    }

    #[test]
    fn files_are_resampled_scaled_and_cut() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.wav");
        wav(&path, 44_100, 5.0, 0.4);
        let render = |v| {
            render_configured(
                Cue::Start,
                Cue::Start.tones(),
                &with_start_cue(path.to_str().unwrap(), v),
                48_000,
            )
        };
        let half = render(0.5);
        assert!(half.len().abs_diff(3 * 48_000) <= 2, "{}", half.len());
        assert!((half[48_000] - 0.2).abs() < 0.01, "{}", half[48_000]);
        assert!((render(2.0)[48_000] - 0.8).abs() < 0.01);
        assert_eq!(render(3.0)[48_000], 1.0);

        let short = dir.path().join("short.wav");
        wav(&short, 16_000, 0.5, 0.4);
        assert_eq!(length(&short).unwrap(), Duration::from_millis(500));
        assert!(load(&short, 48_000).unwrap().len().abs_diff(24_000) <= 2);
    }

    #[test]
    fn silence_at_the_end_is_not_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        wav(&path, 16_000, 0.5, 0.4);
        let mut w = hound::WavWriter::append(&path).unwrap();
        for _ in 0..16_000 {
            w.write_sample(0i16).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(length(&path).unwrap(), Duration::from_millis(500));
    }

    #[test]
    fn unusable_files_fall_back_to_the_default_cue() {
        let dir = tempfile::tempdir().unwrap();
        let garbage = dir.path().join("garbage.wav");
        std::fs::write(&garbage, "not audio").unwrap();
        let empty = dir.path().join("empty.wav");
        wav(&empty, 44_100, 0.0, 0.0);
        let missing = dir.path().join("missing.wav");
        for path in [garbage, empty, missing] {
            let config = with_start_cue(path.to_str().unwrap(), 1.0);
            assert_eq!(
                render_configured(Cue::Start, Cue::Start.tones(), &config, 48_000),
                synthesize(Cue::Start.tones(), 48_000),
                "{}",
                path.display()
            );
        }
    }

    #[test]
    fn translate_cue_tells_on_from_off_unless_a_sound_is_chosen() {
        let config = |spec: &str| AudioConfig {
            translate_cue: spec.into(),
            ..AudioConfig::default()
        };
        let render = |on, spec: &str| {
            render_configured(Cue::Translate, translate_tones(on), &config(spec), 48_000)
        };
        assert_ne!(render(true, "default"), render(false, "default"));
        assert_eq!(render(true, "Tink"), render(false, "Tink"));
        assert_ne!(render(false, "Tink"), render(false, "default"));
        assert_eq!(render(false, "NoSuchSound"), render(false, "default"));
        assert!(render(true, "none").is_empty() && render(false, "none").is_empty());
    }

    #[test]
    fn silent_cues_are_known_before_playing() {
        let config = |spec: &str| AudioConfig {
            translate_cue: spec.into(),
            ..AudioConfig::default()
        };
        for spec in ["default", "Tink", "NoSuchSound"] {
            assert!(!is_silent(Cue::Translate, &config(spec)), "{spec}");
        }
        assert!(is_silent(Cue::Translate, &config("none")));
        assert!(!is_silent(Cue::Start, &config("none")));
        let off = AudioConfig {
            cue_sounds: false,
            ..config("Tink")
        };
        assert!(is_silent(Cue::Translate, &off));
        let volume_zero = AudioConfig {
            cue_volume: 0.0,
            ..config("default")
        };
        assert!(is_silent(Cue::Translate, &volume_zero));
    }

    #[test]
    #[ignore = "plays sounds on the default output"]
    fn configured_cues_are_heard() {
        for spec in ["default", "none", "Tink", "/no/such/file.wav"] {
            play_configured(Cue::Start, &with_start_cue(spec, 0.2));
        }
        play_spec(&CueSpec::Default, Cue::Stop, 0.2).unwrap();
        play_translate(true, &with_start_cue("default", 0.2));
        play_translate(false, &with_start_cue("default", 0.2));
    }

    #[test]
    fn cues_are_short_quiet_and_click_free() {
        for (cue, tones, ms) in [
            ("start", Cue::Start.tones(), 90),
            ("stop", Cue::Stop.tones(), 80),
            ("cancel", Cue::Cancel.tones(), 130),
            ("translate on", translate_tones(true), 90),
            ("translate off", translate_tones(false), 70),
        ] {
            let s = synthesize(tones, 48_000);
            assert!(s.len().abs_diff(48 * ms) <= 2, "{cue:?}: {}", s.len());
            let peak = s.iter().fold(0f32, |m, x| m.max(x.abs()));
            assert!((0.05..0.4).contains(&peak), "{cue:?}: {peak}");
            assert!(s[0].abs() < 0.01 && s[s.len() - 1].abs() < 0.01);
            let jump = s.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
            assert!(jump < 0.06, "{cue:?}: {jump}");
        }
    }
}

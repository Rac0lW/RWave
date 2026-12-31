//! SenseVoice and Qwen3-ASR through the official sherpa-onnx library.
use super::{AsrEngine, AsrError, SAMPLE_RATE, Transcript};
use crate::catalog::{self, Bundle};
use crate::config::{Qwen3AsrConfig, SenseVoiceConfig};
use anyhow::{Context, Result, bail};
use sherpa_onnx::{
    OfflineModelConfig, OfflineQwen3ASRModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig,
};
use std::path::{Path, PathBuf};

/// Longest stretch decoded in one go. The Qwen3-ASR export holds 512 tokens for prompt, audio (13
/// per second) and text together, and SenseVoice starts to skip words in long input.
const MAX_CHUNK: usize = 20 * SAMPLE_RATE as usize;
/// Part at the end of a full chunk that is searched for a pause to cut at.
const CUT_WINDOW: usize = 8 * SAMPLE_RATE as usize;
/// Length over which loudness is measured.
const FRAME: usize = SAMPLE_RATE as usize / 10;
/// RMS of the loudest frame below which a chunk holds no speech (-54 dBFS). Both models can invent
/// a word for silence.
const SILENCE: f32 = 0.002;
/// Room for the text of the densest 20 seconds of speech within the 512 tokens.
const QWEN3_MAX_NEW_TOKENS: i32 = 200;

const SENSEVOICE_LANGUAGES: [&str; 6] = ["auto", "zh", "en", "ja", "ko", "yue"];

pub struct SenseVoiceEngine {
    recognizer: OfflineRecognizer,
    /// `None` leaves it to the model.
    language: Option<String>,
}

impl SenseVoiceEngine {
    pub fn load(config: &SenseVoiceConfig, models: &Path) -> Result<Self> {
        let language = match config.language.trim().to_ascii_lowercase() {
            l if l.is_empty() => "auto".into(),
            l => l,
        };
        if !SENSEVOICE_LANGUAGES.contains(&&*language) {
            bail!(
                "SenseVoice does not cover language `{language}` (use one of: {})",
                SENSEVOICE_LANGUAGES.join(", ")
            );
        }
        let files = ModelFiles::find(&catalog::SENSEVOICE, config.model_dir.as_deref(), models)?;
        let recognizer = files.create(OfflineModelConfig {
            sense_voice: OfflineSenseVoiceModelConfig {
                model: files.path("model.int8.onnx")?,
                language: Some(language.clone()),
                use_itn: config.use_itn,
            },
            tokens: files.path("tokens.txt")?,
            num_threads: config.threads.max(1).into(),
            provider: Some(config.provider.clone()),
            ..OfflineModelConfig::default()
        })?;
        Ok(Self {
            recognizer,
            language: Some(language).filter(|l| l != "auto"),
        })
    }
}

impl AsrEngine for SenseVoiceEngine {
    fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        let heard = transcribe(&self.recognizer, audio)?;
        Ok(Transcript {
            language: self.language.clone().or(heard.language),
            ..heard
        })
    }
}

pub struct Qwen3AsrEngine(OfflineRecognizer);

impl Qwen3AsrEngine {
    pub fn load(config: &Qwen3AsrConfig, models: &Path) -> Result<Self> {
        let files = ModelFiles::find(&catalog::QWEN3_ASR, config.model_dir.as_deref(), models)?;
        let defaults = OfflineQwen3ASRModelConfig::default();
        files
            .create(OfflineModelConfig {
                qwen3_asr: OfflineQwen3ASRModelConfig {
                    conv_frontend: files.path("conv_frontend.onnx")?,
                    encoder: files.path("encoder.int8.onnx")?,
                    decoder: files.path("decoder.int8.onnx")?,
                    tokenizer: files.path("tokenizer")?,
                    max_total_len: config
                        .max_total_len
                        .map_or(defaults.max_total_len, |n| n.get().into()),
                    max_new_tokens: config
                        .max_new_tokens
                        .map_or(QWEN3_MAX_NEW_TOKENS, |n| n.get().into()),
                    hotwords: config.hotwords.clone().filter(|h| !h.trim().is_empty()),
                    ..defaults
                },
                num_threads: config.threads.max(1).into(),
                provider: Some(config.provider.clone()),
                ..OfflineModelConfig::default()
            })
            .map(Self)
    }
}

impl AsrEngine for Qwen3AsrEngine {
    fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        transcribe(&self.0, audio)
    }
}

/// A model directory known to hold every file its engine opens.
struct ModelFiles {
    dir: PathBuf,
}

impl ModelFiles {
    fn find(bundle: &Bundle, custom: Option<&Path>, models: &Path) -> Result<Self> {
        let Some(custom) = custom else {
            if !bundle.installed(models) {
                return Err(AsrError::ModelMissing(bundle.id.into()).into());
            }
            return Ok(Self {
                dir: bundle.dir(models),
            });
        };
        let dir = match custom.strip_prefix("~") {
            Ok(rest) => std::env::home_dir().unwrap_or_default().join(rest),
            Err(_) => custom.to_owned(),
        };
        if let Some(missing) = bundle.missing_file(&dir) {
            bail!("model_dir {} has no `{missing}`", dir.display());
        }
        Ok(Self { dir })
    }

    fn path(&self, name: &str) -> Result<Option<String>> {
        let path = self.dir.join(name);
        let text = path
            .to_str()
            .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
        Ok(Some(text.to_owned()))
    }

    fn create(&self, model_config: OfflineModelConfig) -> Result<OfflineRecognizer> {
        OfflineRecognizer::create(&OfflineRecognizerConfig {
            model_config,
            ..OfflineRecognizerConfig::default()
        })
        .with_context(|| {
            format!(
                "sherpa-onnx cannot load the model in {}",
                self.dir.display()
            )
        })
    }
}

fn transcribe(recognizer: &OfflineRecognizer, audio: &[f32]) -> Result<Transcript> {
    let mut transcript = Transcript::default();
    for chunk in chunks(audio).filter(|chunk| loudest_frame(chunk) >= SILENCE) {
        let stream = recognizer.create_stream();
        stream.accept_waveform(SAMPLE_RATE as i32, chunk);
        recognizer.decode(&stream);
        let result = stream
            .get_result()
            .context("sherpa-onnx returned no result")?;
        append(&mut transcript.text, result.text.trim());
        if transcript.language.is_none() {
            transcript.language = language_of(&result.lang);
        }
    }
    Ok(transcript)
}

/// sherpa-onnx keeps SenseVoice's `<|...|>` tags out of the text, but reports the language as one.
fn language_of(tag: &str) -> Option<String> {
    let lang = tag.trim_start_matches("<|").trim_end_matches("|>");
    (!lang.is_empty()).then(|| lang.to_owned())
}

/// Cuts long audio at its pauses.
fn chunks(mut audio: &[f32]) -> impl Iterator<Item = &[f32]> {
    std::iter::from_fn(move || {
        if audio.is_empty() {
            return None;
        }
        let end = if audio.len() <= MAX_CHUNK {
            audio.len()
        } else {
            let start = MAX_CHUNK - CUT_WINDOW;
            let quietest = audio[start..MAX_CHUNK]
                .as_chunks::<FRAME>()
                .0
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| rms(*a).total_cmp(&rms(*b)))
                .map_or(0, |(i, _)| i);
            start + quietest * FRAME + FRAME / 2
        };
        let (chunk, rest) = audio.split_at(end);
        audio = rest;
        Some(chunk)
    })
}

fn rms(frame: &[f32]) -> f32 {
    (frame.iter().map(|s| s * s).sum::<f32>() / frame.len().max(1) as f32).sqrt()
}

fn loudest_frame(audio: &[f32]) -> f32 {
    audio.chunks(FRAME).map(rms).fold(0.0, f32::max)
}

/// Adds the text of the next chunk, with a space unless it touches Chinese or Japanese.
fn append(text: &mut String, next: &str) {
    let unspaced = |c: Option<char>| {
        c.is_none_or(|c| matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}'))
    };
    if !unspaced(text.chars().last()) && !unspaced(next.chars().next()) {
        text.push(' ');
    }
    text.push_str(next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::decode::load_16k_mono;
    use crate::paths;

    const SECOND: usize = SAMPLE_RATE as usize;

    #[test]
    fn long_audio_is_cut_at_pauses_without_losing_samples() {
        let mut audio = vec![0.5; 50 * SECOND];
        audio[15 * SECOND..16 * SECOND].fill(0.0);
        let parts: Vec<_> = chunks(&audio).collect();
        assert!(parts.iter().all(|p| p.len() <= MAX_CHUNK));
        assert_eq!(parts.concat(), audio);
        assert!((15 * SECOND..16 * SECOND).contains(&parts[0].len()));
        assert_eq!(chunks(&audio[..MAX_CHUNK]).count(), 1);
        assert_eq!(chunks(&[]).count(), 0);
    }

    #[test]
    fn chunk_texts_join_as_written() {
        let join = |parts: &[&str]| {
            let mut text = String::new();
            parts.iter().for_each(|p| append(&mut text, p));
            text
        };
        assert_eq!(join(&["Hello there.", "", "Bye."]), "Hello there. Bye.");
        assert_eq!(join(&["你好。", "世界", "OK"]), "你好。世界OK");
        assert_eq!(join(&["", "hi"]), "hi");
    }

    #[test]
    fn language_tags_are_unwrapped() {
        assert_eq!(language_of("<|zh|>").as_deref(), Some("zh"));
        assert_eq!(language_of(""), None);
    }

    #[test]
    fn missing_models_and_bad_settings_are_explained() {
        let models = tempfile::tempdir().unwrap();
        let sensevoice = |config| {
            let e = SenseVoiceEngine::load(&config, models.path())
                .err()
                .unwrap();
            e.to_string()
        };
        let e = sensevoice(SenseVoiceConfig::default());
        assert!(e.contains("rwasr model pull sensevoice-small"), "{e}");
        let e = sensevoice(SenseVoiceConfig {
            language: "fr".into(),
            ..SenseVoiceConfig::default()
        });
        assert!(e.contains("`fr`") && e.contains("yue"), "{e}");
        let e = sensevoice(SenseVoiceConfig {
            model_dir: Some(models.path().into()),
            ..SenseVoiceConfig::default()
        });
        assert!(e.contains("has no `model.int8.onnx`"), "{e}");
        let e = Qwen3AsrEngine::load(&Qwen3AsrConfig::default(), models.path())
            .err()
            .unwrap()
            .to_string();
        assert!(e.contains("rwasr model pull qwen3-asr-0.6b"), "{e}");
    }

    /// English, a pause and Chinese, repeated past the length of one chunk.
    fn check_live(engine: &mut dyn AsrEngine, english: &str, chinese: &str) {
        let wavs = catalog::SENSEVOICE
            .dir(&paths::models_dir())
            .join("test_wavs");
        let load = |name| load_16k_mono(&wavs.join(name)).unwrap();
        let (en, zh) = (load("en.wav"), load("zh.wav"));
        let mut transcribe = |audio: &[f32]| {
            let transcript = engine.transcribe(audio).unwrap();
            println!(
                "{:.1}s {transcript:?}",
                audio.len() as f32 / SAMPLE_RATE as f32
            );
            assert!(!transcript.text.contains("<|"));
            transcript.text.to_lowercase()
        };
        assert!(transcribe(&en).contains(english));
        assert!(transcribe(&zh).contains(chinese));
        assert_eq!(transcribe(&vec![0.0; 2 * SECOND]), "");
        let pause = vec![0.0; SECOND];
        let long = [&en[..], &pause, &zh, &pause].concat().repeat(3);
        let text = transcribe(&long);
        assert_eq!(text.matches(english).count(), 3, "{text}");
        assert_eq!(text.matches(chinese).count(), 3, "{text}");
    }

    #[test]
    #[ignore = "needs `rwasr model pull sensevoice-small`"]
    fn sensevoice_transcribes_chinese_and_english() {
        let config = SenseVoiceConfig::default();
        let mut engine = SenseVoiceEngine::load(&config, &paths::models_dir()).unwrap();
        check_live(
            &mut engine,
            "for the boy and presented him with",
            "早上九点至下午五点",
        );
    }

    /// The model picks simplified or traditional characters as it likes; 早上九 is both.
    #[test]
    #[ignore = "needs both `rwasr model pull qwen3-asr-0.6b` and `sensevoice-small`"]
    fn qwen3_asr_transcribes_chinese_and_english() {
        let config = Qwen3AsrConfig::default();
        let mut engine = Qwen3AsrEngine::load(&config, &paths::models_dir()).unwrap();
        check_live(&mut engine, "for the boy and presented him with", "早上九");
    }
}

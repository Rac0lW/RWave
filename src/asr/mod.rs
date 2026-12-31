mod cloud;
#[cfg(feature = "sherpa")]
mod sherpa;
mod tinyasr;

pub use cloud::CloudAsrEngine;
pub use tinyasr::TinyAsrEngine;

use crate::config::{Config, EngineKind};
use crate::paths;
use anyhow::Result;
use serde::Serialize;

/// Sample rate of all audio handed to an engine (mono f32).
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, thiserror::Error)]
pub enum AsrError {
    #[error(
        "this rwasr was built without the `sherpa` feature, which `{0}` needs; reinstall with `cargo install --path .` (default features), or use `tinyasr` or `cloud`"
    )]
    NotBuiltIn(&'static str),
    #[error("model `{0}` is not installed; run `rwasr model pull {0}`")]
    ModelMissing(String),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Word {
    pub text: String,
    pub start: f32,
    pub end: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub words: Vec<Word>,
}

pub trait AsrEngine: Send {
    /// Transcribes 16 kHz mono audio. Silence gives an empty text.
    fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript>;
}

/// Whether this binary contains the engine.
pub fn built_in(engine: EngineKind) -> bool {
    match engine {
        EngineKind::TinyAsr | EngineKind::Cloud => true,
        EngineKind::SenseVoice | EngineKind::Qwen3Asr => cfg!(feature = "sherpa"),
    }
}

pub fn require_built_in(engine: EngineKind) -> Result<()> {
    if !built_in(engine) {
        return Err(AsrError::NotBuiltIn(engine.name()).into());
    }
    Ok(())
}

pub fn create(config: &Config) -> Result<Box<dyn AsrEngine>> {
    match config.asr.engine {
        EngineKind::TinyAsr => Ok(Box::new(TinyAsrEngine::load(
            &config.asr.tinyasr,
            &paths::models_dir(),
        )?)),
        EngineKind::Cloud => Ok(Box::new(CloudAsrEngine::new(&config.asr.cloud)?)),
        #[cfg(feature = "sherpa")]
        EngineKind::SenseVoice => Ok(Box::new(sherpa::SenseVoiceEngine::load(
            &config.asr.sensevoice,
            &paths::models_dir(),
        )?)),
        #[cfg(feature = "sherpa")]
        EngineKind::Qwen3Asr => Ok(Box::new(sherpa::Qwen3AsrEngine::load(
            &config.asr.qwen3_asr,
            &paths::models_dir(),
        )?)),
        #[cfg(not(feature = "sherpa"))]
        kind @ (EngineKind::SenseVoice | EngineKind::Qwen3Asr) => {
            Err(AsrError::NotBuiltIn(kind.name()).into())
        }
    }
}

#[cfg(all(test, not(feature = "sherpa")))]
mod tests {
    use super::*;

    #[test]
    fn engines_that_are_not_built_in_say_how_to_get_them() {
        for engine in [EngineKind::SenseVoice, EngineKind::Qwen3Asr] {
            let mut config = Config::default();
            config.asr.engine = engine;
            let error = create(&config).err().unwrap().to_string();
            assert!(error.contains("`sherpa` feature"), "{error}");
            assert!(error.contains(engine.name()), "{error}");
        }
    }
}

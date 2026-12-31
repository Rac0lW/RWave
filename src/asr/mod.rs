mod cloud;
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
    #[error("{}: Phase 2 engine — coming next. Use `tinyasr` or `cloud` for now", .0.name())]
    Phase2(EngineKind),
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

pub fn create(config: &Config) -> Result<Box<dyn AsrEngine>> {
    match config.asr.engine {
        EngineKind::TinyAsr => Ok(Box::new(TinyAsrEngine::load(
            &config.asr.tinyasr,
            &paths::models_dir(),
        )?)),
        EngineKind::Cloud => Ok(Box::new(CloudAsrEngine::new(&config.asr.cloud)?)),
        kind @ (EngineKind::SenseVoice | EngineKind::Qwen3Asr) => {
            Err(AsrError::Phase2(kind).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_2_engines_say_so() {
        for engine in [EngineKind::SenseVoice, EngineKind::Qwen3Asr] {
            let mut config = Config::default();
            config.asr.engine = engine;
            let error = create(&config).err().unwrap().to_string();
            assert!(error.contains("Phase 2 engine — coming next"), "{error}");
        }
    }
}

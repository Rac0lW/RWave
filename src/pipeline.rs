use crate::asr::{self, AsrEngine, Transcript};
use crate::cli::AsrOverrides;
use crate::config::{Config, EngineKind};
use crate::polish::Polisher;
use anyhow::Result;

/// Speech to final text: the configured engine plus optional polish.
pub struct Pipeline {
    engine: Box<dyn AsrEngine>,
    polisher: Option<Polisher>,
}

pub struct Outcome {
    pub text: String,
    pub raw: Transcript,
}

impl Pipeline {
    pub fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            engine: asr::create(config)?,
            polisher: config.polish.enabled.then(|| Polisher::new(&config.polish)),
        })
    }

    pub fn run(&mut self, audio: &[f32]) -> Result<Outcome> {
        let raw = self.engine.transcribe(audio)?;
        let text = match &self.polisher {
            Some(polisher) => polisher.polish_or_raw(&raw.text),
            None => raw.text.clone(),
        };
        Ok(Outcome { text, raw })
    }
}

/// Applies command-line overrides to the loaded config.
pub fn apply_overrides(config: &mut Config, args: &AsrOverrides) {
    if let Some(engine) = args.engine {
        config.asr.engine = engine;
    }
    if let Some(lang) = &args.lang {
        config.asr.tinyasr.lang = lang.clone();
        config.asr.sensevoice.language = lang.clone();
        config.asr.cloud.language = Some(lang.clone());
        if config.asr.engine == EngineKind::Qwen3Asr {
            tracing::warn!("--lang has no effect: qwen3-asr always detects the language");
        }
    }
    if args.polish {
        config.polish.enabled = true;
    } else if args.no_polish {
        config.polish.enabled = false;
    }
}

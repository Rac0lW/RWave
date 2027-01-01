use crate::asr::{self, AsrEngine, Transcript};
use crate::cli::AsrOverrides;
use crate::config::{Config, EngineKind};
use crate::polish::Polisher;
use anyhow::Result;
use std::time::{Duration, Instant};

/// Speech to final text: the configured engine plus optional polish or translation.
pub struct Pipeline {
    engine: Box<dyn AsrEngine>,
    polisher: Option<Polisher>,
    translator: Option<Polisher>,
    always_translate: bool,
}

pub struct Outcome {
    pub text: String,
    pub raw: Transcript,
    /// Whether `text` comes from the LLM.
    pub polished: bool,
    /// Whether the LLM was also asked to translate.
    pub translated: bool,
    pub elapsed: Duration,
}

impl Pipeline {
    /// `always_translate` makes `run` translate. It needs `translate.enabled`.
    pub fn new(config: &Config, always_translate: bool) -> Result<Self> {
        Ok(Self {
            engine: asr::create(config)?,
            polisher: config.polish.enabled.then(|| Polisher::new(&config.polish)),
            translator: config
                .translate
                .enabled
                .then(|| Polisher::for_translate(&config.polish, &config.translate)),
            always_translate,
        })
    }

    pub fn run(&mut self, audio: &[f32]) -> Result<Outcome> {
        self.run_with_translate(audio, self.always_translate)
    }

    /// Translation replaces polish, as its prompt cleans the text up too.
    pub fn run_with_translate(&mut self, audio: &[f32], translate: bool) -> Result<Outcome> {
        let start = Instant::now();
        let raw = self.engine.transcribe(audio)?;
        let editor = if translate {
            &self.translator
        } else {
            &self.polisher
        };
        let polished = editor
            .as_ref()
            .and_then(|polisher| polisher.polish_or_warn(&raw.text));
        Ok(Outcome {
            polished: polished.is_some(),
            translated: translate && polished.is_some(),
            text: polished.unwrap_or_else(|| raw.text.clone()),
            raw,
            elapsed: start.elapsed(),
        })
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
    if args.translates() {
        config.translate.enabled = true;
    }
    if let Some(language) = &args.to {
        config.translate.target_language = language.clone();
        // It would replace the prompt that names the language.
        config.translate.system_prompt = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_http::serve_once;

    struct Fixed(&'static str);

    impl AsrEngine for Fixed {
        fn transcribe(&mut self, _: &[f32]) -> Result<Transcript> {
            Ok(Transcript {
                text: self.0.into(),
                ..Transcript::default()
            })
        }
    }

    fn pipeline(url: &str, always_translate: bool) -> Pipeline {
        let mut config = Config::default();
        config.polish.base_url = url.into();
        config.translate.enabled = true;
        Pipeline {
            engine: Box::new(Fixed("你好")),
            polisher: None,
            translator: Some(Polisher::for_translate(&config.polish, &config.translate)),
            always_translate,
        }
    }

    const HELLO: &str = r#"{"choices":[{"message":{"content":"Hello"}}]}"#;

    #[test]
    fn translation_works_without_polish_and_only_on_request() {
        let (url, server) = serve_once("200 OK", HELLO, Duration::ZERO);
        let mut pipeline = pipeline(&url, false);
        let plain = pipeline.run(&[]).unwrap();
        assert_eq!((&*plain.text, plain.translated), ("你好", false));
        let outcome = pipeline.run_with_translate(&[], true).unwrap();
        assert_eq!((&*outcome.text, &*outcome.raw.text), ("Hello", "你好"));
        assert!(outcome.translated && outcome.polished);
        let request = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(request.contains("into natural English"), "{request}");
    }

    #[test]
    fn always_translate_applies_to_plain_runs() {
        let (url, _server) = serve_once("200 OK", HELLO, Duration::ZERO);
        let outcome = pipeline(&url, true).run(&[]).unwrap();
        assert_eq!((&*outcome.text, outcome.translated), ("Hello", true));
    }

    #[test]
    fn a_failed_translation_keeps_the_raw_transcript() {
        let (url, _server) = serve_once("500 Internal Server Error", "{}", Duration::ZERO);
        let outcome = pipeline(&url, false).run_with_translate(&[], true).unwrap();
        assert_eq!(outcome.text, "你好");
        assert!(!outcome.translated && !outcome.polished);
    }
}

use super::{AsrEngine, AsrError, Transcript, Word};
use crate::catalog::{self, Pack};
use crate::config::TinyAsrConfig;
use anyhow::{Context, Result, anyhow, bail};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use tinyasr::{Models, Transcription, lid};

/// Language identification needs no more than this much of a recording.
const LID_SAMPLES: usize = 60 * super::SAMPLE_RATE as usize;

pub struct TinyAsrEngine {
    config: TinyAsrConfig,
    dir: PathBuf,
    /// The configured pack first, then the other installed ones.
    packs: Vec<&'static Pack>,
    loaded: HashMap<&'static str, Models>,
    lid: Option<lid::Model>,
}

impl TinyAsrEngine {
    pub fn load(config: &TinyAsrConfig, dir: &Path) -> Result<Self> {
        let configured = catalog::find(&config.model).with_context(|| {
            format!(
                "unknown TinyASR model `{}` (see `rwave model list`)",
                config.model
            )
        })?;
        if !configured.installed(dir) || !dir.join(catalog::VAD).is_file() {
            return Err(AsrError::ModelMissing(configured.id.into()).into());
        }
        let others = catalog::PACKS
            .iter()
            .filter(|p| p.id != configured.id && p.installed(dir));
        let mut engine = Self {
            config: config.clone(),
            dir: dir.to_owned(),
            packs: std::iter::once(configured).chain(others).collect(),
            loaded: HashMap::new(),
            lid: None,
        };
        let first = if engine.is_auto() {
            if engine.languages().len() > 1 {
                engine.lid = Some(engine.load_lid()?);
            }
            configured
        } else {
            engine.pack_for(&config.lang)?
        };
        engine.ensure_loaded(first)?;
        Ok(engine)
    }

    fn is_auto(&self) -> bool {
        self.config.lang.is_empty() || self.config.lang.eq_ignore_ascii_case("auto")
    }

    fn languages(&self) -> Vec<&'static str> {
        let mut langs = Vec::new();
        for lang in self.packs.iter().flat_map(|p| p.langs()) {
            if !langs.contains(&lang) {
                langs.push(lang);
            }
        }
        langs
    }

    fn load_lid(&self) -> Result<lid::Model> {
        let path = self.dir.join(catalog::LID);
        if !path.is_file() {
            return Err(AsrError::ModelMissing(self.config.model.clone()).into());
        }
        let mut model = lid::Model::from_file(path).map_err(|e| anyhow!("loading tinylid: {e}"))?;
        model
            .set_vad(&std::fs::read(self.dir.join(catalog::VAD))?)
            .map_err(|e| anyhow!("loading Silero VAD: {e}"))?;
        model.set_threads(self.config.threads);
        Ok(model)
    }

    fn pack_for(&self, lang: &str) -> Result<&'static Pack> {
        if let Some(pack) = self.packs.iter().find(|p| p.has_lang(lang)) {
            return Ok(pack);
        }
        match catalog::PACKS.iter().find(|p| p.has_lang(lang)) {
            Some(pack) => Err(AsrError::ModelMissing(pack.id.into()).into()),
            None => bail!("no TinyASR model covers language `{lang}`"),
        }
    }

    fn ensure_loaded(&mut self, pack: &'static Pack) -> Result<()> {
        if self.loaded.contains_key(pack.id) {
            return Ok(());
        }
        let path = self.dir.join(pack.file());
        let mut models = Models::load_file(&path, self.dir.join(catalog::VAD))
            .map_err(|e| anyhow!("loading {}: {e}", path.display()))?;
        models.set_threads(self.config.threads.max(1));
        if self.config.use_tinypar {
            let para = self.dir.join(catalog::PARAGRAPHS);
            if let Err(e) = models.set_para_file(Some(&para)) {
                tracing::warn!("paragraph model unavailable, continuing without it: {e}");
            }
        }
        self.loaded.insert(pack.id, models);
        Ok(())
    }

    fn choose_language(&self, audio: &[f32]) -> String {
        if !self.is_auto() {
            return self.config.lang.clone();
        }
        let candidates = self.languages();
        let heard = self
            .lid
            .as_ref()
            .and_then(|lid| lid.detect(&audio[..audio.len().min(LID_SAMPLES)], &candidates));
        match heard {
            Some((lang, p)) => {
                tracing::debug!("detected language {lang} (p={p:.2})");
                lang
            }
            None => candidates[0].to_owned(),
        }
    }
}

impl AsrEngine for TinyAsrEngine {
    fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        let lang = self.choose_language(audio);
        let pack = self.pack_for(&lang)?;
        self.ensure_loaded(pack)?;
        let models = &self.loaded[pack.id];
        let mut transcription =
            Transcription::new(models, &lang, self.config.beam.max(1)).map_err(|e| anyhow!(e))?;
        transcription.push(audio);
        transcription.finish();
        let words: Vec<tinyasr::Word> = transcription.by_ref().flatten().collect();
        Ok(Transcript {
            text: join_words(&words),
            language: Some(transcription.lang().to_owned()),
            words: words
                .into_iter()
                .filter(|w| !w.text.trim().is_empty())
                .map(|w| Word {
                    text: w.text,
                    start: w.start,
                    end: w.end,
                })
                .collect(),
        })
    }
}

/// Joins words as written: `join` marks a word without a space before it (Chinese characters,
/// tinypar line breaks).
fn join_words(words: &[tinyasr::Word]) -> String {
    let mut text = String::new();
    for word in words {
        if !word.join && !text.is_empty() && !text.ends_with('\n') {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(spec: &[(&str, bool)]) -> Vec<tinyasr::Word> {
        spec.iter()
            .map(|&(text, join)| tinyasr::Word {
                text: text.into(),
                start: 0.0,
                end: 0.0,
                join,
            })
            .collect()
    }

    #[test]
    fn chinese_characters_get_no_spaces() {
        let w = words(&[("你", false), ("好，", true), ("世", true), ("界。", true)]);
        assert_eq!(join_words(&w), "你好，世界。");
    }

    #[test]
    fn english_words_get_spaces() {
        let w = words(&[("Hello,", false), ("big", false), ("world.", false)]);
        assert_eq!(join_words(&w), "Hello, big world.");
    }

    #[test]
    fn mixed_text_follows_join() {
        let w = words(&[
            ("我", false),
            ("用", true),
            ("Rust", false),
            ("写", false),
            ("码", true),
        ]);
        assert_eq!(join_words(&w), "我用 Rust 写码");
    }

    #[test]
    fn paragraph_breaks_carry_no_stray_spaces() {
        let w = words(&[("One.", false), ("\n\n", true), ("Two.", false)]);
        assert_eq!(join_words(&w), "One.\n\nTwo.");
        assert_eq!(join_words(&[]), "");
    }

    #[test]
    fn missing_model_names_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let e = TinyAsrEngine::load(&TinyAsrConfig::default(), dir.path())
            .err()
            .unwrap();
        assert!(e.to_string().contains("rwave model pull zh"), "{e}");
    }

    #[test]
    fn configured_pack_wins_for_a_shared_language() {
        let engine = TinyAsrEngine {
            config: TinyAsrConfig::default(),
            dir: PathBuf::new(),
            packs: ["en-ru-uk", "en-es-it-pt"]
                .map(|id| catalog::find(id).unwrap())
                .to_vec(),
            loaded: HashMap::new(),
            lid: None,
        };
        assert_eq!(engine.pack_for("en").unwrap().id, "en-ru-uk");
        assert_eq!(engine.pack_for("es").unwrap().id, "en-es-it-pt");
        assert!(
            engine
                .pack_for("ja")
                .unwrap_err()
                .to_string()
                .contains("pull ja")
        );
        assert_eq!(engine.languages(), ["en", "ru", "uk", "es", "it", "pt"]);
    }
}

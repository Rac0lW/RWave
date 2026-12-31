//! The models rwasr knows about, and what is on disk.
use crate::config::{AsrConfig, EngineKind};
use std::path::{Path, PathBuf};

/// A TinyASR recognizer. Its id lists the language codes it covers, joined by `-`.
#[derive(Debug, PartialEq, Eq)]
pub struct Pack {
    pub id: &'static str,
    /// Download size.
    pub mb: u32,
}

impl Pack {
    pub fn langs(&self) -> impl Iterator<Item = &'static str> {
        self.id.split('-')
    }

    pub fn has_lang(&self, lang: &str) -> bool {
        let base = lang.split(['-', '_']).next().unwrap_or(lang);
        self.langs().any(|l| l.eq_ignore_ascii_case(base))
    }

    pub fn file(&self) -> String {
        format!("{}.tzf", self.id)
    }

    pub fn installed(&self, dir: &Path) -> bool {
        dir.join(self.file()).is_file()
    }
}

pub const VAD: &str = "silero_vad.onnx";
pub const LID: &str = "tinylid.bin";
pub const PARAGRAPHS: &str = "tinypar.tpar";
/// Files every pack needs.
pub const SUPPORT_FILES: [&str; 3] = [VAD, LID, PARAGRAPHS];

/// A model for sherpa-onnx, unpacked into a directory named after its id.
#[derive(Debug)]
pub struct Bundle {
    pub id: &'static str,
    pub engine: EngineKind,
    /// Download size.
    pub mb: u32,
    /// Name in the sherpa-onnx `asr-models` release, without `.tar.bz2`.
    #[cfg_attr(not(feature = "sherpa"), allow(dead_code))]
    pub archive: &'static str,
    /// Files the engine opens.
    files: &'static [&'static str],
}

impl Bundle {
    pub fn dir(&self, models: &Path) -> PathBuf {
        models.join(self.id)
    }

    pub fn installed(&self, models: &Path) -> bool {
        self.missing_file(&self.dir(models)).is_none()
    }

    pub fn missing_file(&self, dir: &Path) -> Option<&'static str> {
        self.files.iter().copied().find(|f| !dir.join(f).is_file())
    }
}

pub static SENSEVOICE: Bundle = Bundle {
    id: "sensevoice-small",
    engine: EngineKind::SenseVoice,
    mb: 166,
    archive: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09",
    files: &["model.int8.onnx", "tokens.txt"],
};

pub static QWEN3_ASR: Bundle = Bundle {
    id: "qwen3-asr-0.6b",
    engine: EngineKind::Qwen3Asr,
    mb: 879,
    archive: "sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25",
    files: &[
        "conv_frontend.onnx",
        "encoder.int8.onnx",
        "decoder.int8.onnx",
        "tokenizer/vocab.json",
        "tokenizer/merges.txt",
        "tokenizer/tokenizer_config.json",
    ],
};

pub static BUNDLES: [&Bundle; 2] = [&SENSEVOICE, &QWEN3_ASR];

macro_rules! packs {
    ($($id:literal $mb:literal,)*) => { &[$(Pack { id: $id, mb: $mb }),*] };
}

pub const PACKS: &[Pack] = packs![
    "zh" 37, "yue" 40, "en-es-it-pt" 32, "en-ru-uk" 33, "en-fa" 30, "en-km" 30, "ja" 39, "ko" 38,
    "fr-de" 32, "am" 37, "ar" 31, "be" 37, "bg-sr-hr-bs-sl-mk" 37, "bn" 36, "el" 36, "fa" 36,
    "gu-bn-pa-si-or-as" 38, "he" 38, "hi-mr-ur" 32, "hu-fi-et" 38, "id-ms" 31, "ka-hy" 37,
    "kk-ky" 38, "ku" 37, "lt-lv" 37, "mn" 37, "my" 36, "nl-sv-no-da-is-af" 38, "pl-cs-sk" 32,
    "ro-sq" 37, "ta-te-kn-ml" 39, "tg" 37, "th-lo" 37, "tk" 37, "tr-az" 31, "tt-ba" 38, "uz" 34,
    "vi" 37,
];

/// Anything `rwasr model` can manage.
#[derive(Clone, Copy, Debug)]
pub enum Model {
    Pack(&'static Pack),
    Bundle(&'static Bundle),
}

impl Model {
    pub fn all() -> impl Iterator<Item = Self> {
        let bundles = BUNDLES.into_iter().map(Self::Bundle);
        PACKS.iter().map(Self::Pack).chain(bundles)
    }

    pub fn find(id: &str) -> Option<Self> {
        Self::all().find(|m| m.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Pack(pack) => pack.id,
            Self::Bundle(bundle) => bundle.id,
        }
    }

    pub fn engine(self) -> EngineKind {
        match self {
            Self::Pack(_) => EngineKind::TinyAsr,
            Self::Bundle(bundle) => bundle.engine,
        }
    }

    pub fn mb(self) -> u32 {
        match self {
            Self::Pack(pack) => pack.mb,
            Self::Bundle(bundle) => bundle.mb,
        }
    }

    pub fn installed(self, dir: &Path) -> bool {
        match self {
            Self::Pack(pack) => pack.installed(dir),
            Self::Bundle(bundle) => bundle.installed(dir),
        }
    }

    /// Installed together with everything it needs.
    pub fn ready(self, dir: &Path) -> bool {
        let support = match self {
            Self::Pack(_) => SUPPORT_FILES.iter().all(|f| dir.join(f).is_file()),
            Self::Bundle(_) => true,
        };
        support && self.installed(dir)
    }

    pub fn is_selected(self, asr: &AsrConfig) -> bool {
        self.engine() == asr.engine
            && match self {
                Self::Pack(pack) => pack.id == asr.tinyasr.model,
                Self::Bundle(_) => true,
            }
    }
}

pub fn find(id: &str) -> Option<&'static Pack> {
    PACKS.iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_match_by_base_language() {
        let pack = find("en-es-it-pt").unwrap();
        assert!(pack.has_lang("en") && pack.has_lang("pt-BR") && pack.has_lang("ES"));
        assert!(!pack.has_lang("zh"));
        assert!(find("../etc/passwd").is_none());
    }
}

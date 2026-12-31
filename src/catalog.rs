//! The models rwasr knows about, and what is on disk.
use std::path::Path;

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

/// Models announced for Phase 2: listed, but not downloadable yet.
pub const PHASE_2: [&str; 2] = ["sensevoice-small", "qwen3-asr-0.6b"];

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

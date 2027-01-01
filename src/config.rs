use crate::theme::Theme;
use crate::{catalog, paths};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

/// Keys that hold credentials. Their values are masked in every listing.
pub const SECRET_KEYS: [&str; 2] = ["asr.cloud.api_key", "polish.api_key"];
/// Valid keys that have no default, so they are absent from a serialized default config.
const OPTIONAL_KEYS: [&str; 10] = [
    "asr.sensevoice.model_dir",
    "asr.qwen3_asr.hotwords",
    "asr.qwen3_asr.max_total_len",
    "asr.qwen3_asr.max_new_tokens",
    "asr.qwen3_asr.model_dir",
    "asr.cloud.api_key",
    "asr.cloud.language",
    "polish.api_key",
    "polish.system_prompt",
    "translate.system_prompt",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
pub enum EngineKind {
    #[default]
    #[serde(rename = "tinyasr")]
    #[value(name = "tinyasr")]
    TinyAsr,
    #[serde(rename = "sensevoice")]
    #[value(name = "sensevoice")]
    SenseVoice,
    #[serde(rename = "qwen3-asr")]
    #[value(name = "qwen3-asr")]
    Qwen3Asr,
    #[serde(rename = "cloud")]
    #[value(name = "cloud")]
    Cloud,
}

impl EngineKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::TinyAsr => "tinyasr",
            Self::SenseVoice => "sensevoice",
            Self::Qwen3Asr => "qwen3-asr",
            Self::Cloud => "cloud",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&mask(&self.0))
    }
}

pub fn mask(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() < 12 {
        return "****".into();
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub asr: AsrConfig,
    pub polish: PolishConfig,
    pub translate: TranslateConfig,
    pub hotkey: HotkeyConfig,
    pub audio: AudioConfig,
    pub output: OutputConfig,
    pub history: HistoryConfig,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AsrConfig {
    pub engine: EngineKind,
    pub tinyasr: TinyAsrConfig,
    pub sensevoice: SenseVoiceConfig,
    pub qwen3_asr: Qwen3AsrConfig,
    pub cloud: CloudConfig,
}

impl AsrConfig {
    /// Id of the model that the selected engine uses.
    pub fn model_name(&self) -> &str {
        match self.engine {
            EngineKind::TinyAsr => &self.tinyasr.model,
            EngineKind::SenseVoice => catalog::SENSEVOICE.id,
            EngineKind::Qwen3Asr => catalog::QWEN3_ASR.id,
            EngineKind::Cloud => &self.cloud.model,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TinyAsrConfig {
    pub model: String,
    pub lang: String,
    pub threads: usize,
    pub beam: usize,
    pub use_tinypar: bool,
}

impl Default for TinyAsrConfig {
    fn default() -> Self {
        Self {
            model: "zh".into(),
            lang: "auto".into(),
            threads: 4,
            beam: 4,
            use_tinypar: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SenseVoiceConfig {
    pub language: String,
    /// Write numbers and punctuation the way people do ("9:30" instead of "half past nine").
    pub use_itn: bool,
    pub threads: u16,
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_dir: Option<PathBuf>,
}

impl Default for SenseVoiceConfig {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            use_itn: true,
            threads: 4,
            provider: "cpu".into(),
            model_dir: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Qwen3AsrConfig {
    pub threads: u16,
    pub provider: String,
    /// Comma-separated words the model should prefer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hotwords: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_total_len: Option<NonZeroU16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_new_tokens: Option<NonZeroU16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_dir: Option<PathBuf>,
}

impl Default for Qwen3AsrConfig {
    fn default() -> Self {
        Self {
            threads: 4,
            provider: "cpu".into(),
            hotwords: None,
            max_total_len: None,
            max_new_tokens: None,
            model_dir: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CloudConfig {
    pub base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<Secret>,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    pub timeout_secs: u64,
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".into(),
            api_key: None,
            model: "whisper-1".into(),
            language: None,
            timeout_secs: 30,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PolishPreset {
    #[default]
    Clean,
    Code,
    Concise,
    TranslateEn,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PolishConfig {
    pub enabled: bool,
    pub base_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<Secret>,
    pub model: String,
    pub timeout_secs: u64,
    pub preset: PolishPreset,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    pub glossary: Vec<String>,
}

impl Default for PolishConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: "https://api.openai.com/v1".into(),
            api_key: None,
            model: "gpt-4o-mini".into(),
            timeout_secs: 15,
            preset: PolishPreset::Clean,
            system_prompt: None,
            glossary: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[allow(clippy::enum_variant_names)] // the names are the config values
pub enum HotkeyKey {
    #[default]
    RightOption,
    LeftOption,
    AnyOption,
}

/// The key that switches translation while recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslateKey {
    #[default]
    RightShift,
    LeftShift,
    AnyShift,
    RightCommand,
    LeftCommand,
    Control,
    /// The Option key that does not record.
    OtherOption,
}

impl TranslateKey {
    pub fn name(self) -> &'static str {
        match self {
            Self::RightShift => "right Shift",
            Self::LeftShift => "left Shift",
            Self::AnyShift => "Shift",
            Self::RightCommand => "right Command",
            Self::LeftCommand => "left Command",
            Self::Control => "Control",
            Self::OtherOption => "the other Option",
        }
    }

    /// With either Option recording, no other one is left.
    pub fn conflicts_with(self, hotkey: HotkeyKey) -> bool {
        self == Self::OtherOption && hotkey == HotkeyKey::AnyOption
    }
}

/// Uses the endpoint, key, timeout and glossary of `[polish]`, whether or not polish is enabled.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TranslateConfig {
    pub enabled: bool,
    pub key: TranslateKey,
    /// The name of a language, or `auto` for Chinese to English and anything else to Chinese.
    #[serde(deserialize_with = "not_blank")]
    pub target_language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            key: TranslateKey::RightShift,
            target_language: "English".into(),
            system_prompt: None,
        }
    }
}

impl TranslateConfig {
    pub fn is_auto(&self) -> bool {
        self.target_language.eq_ignore_ascii_case("auto")
    }

    pub fn custom_prompt(&self) -> Option<&str> {
        let prompt = self.system_prompt.as_deref();
        prompt.filter(|p| !p.trim().is_empty())
    }

    /// What translation does, for a status line.
    pub fn direction(&self) -> String {
        if self.custom_prompt().is_some() {
            "custom prompt".into()
        } else if self.is_auto() {
            "Chinese <-> English".into()
        } else {
            format!("-> {}", self.target_language)
        }
    }
}

fn not_blank<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let text = String::deserialize(d)?;
    if text.trim().is_empty() {
        return Err(serde::de::Error::custom("the language must not be empty"));
    }
    Ok(text.trim().to_owned())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotkeyMode {
    #[default]
    Hybrid,
    Toggle,
    Hold,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HotkeyConfig {
    pub key: HotkeyKey,
    pub mode: HotkeyMode,
    pub hold_threshold_ms: u64,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            key: HotkeyKey::RightOption,
            mode: HotkeyMode::Hybrid,
            hold_threshold_ms: 400,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AudioConfig {
    pub input_device: String,
    #[serde(deserialize_with = "clamped_percent")]
    pub duck_percent: u8,
    pub cue_sounds: bool,
    /// `default`, `none`, the name of a macOS system sound or an audio file.
    pub start_cue: String,
    pub stop_cue: String,
    pub cancel_cue: String,
    pub translate_cue: String,
    #[serde(
        deserialize_with = "clamped_volume",
        serialize_with = "shortest_decimal"
    )]
    pub cue_volume: f32,
}

pub const MAX_CUE_VOLUME: f32 = 2.0;

fn clamped_percent<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    Ok(i64::deserialize(d)?.clamp(0, 100) as u8)
}

fn clamped_volume<'de, D: Deserializer<'de>>(d: D) -> Result<f32, D::Error> {
    let volume = f32::deserialize(d)?;
    if volume.is_nan() {
        return Err(serde::de::Error::custom("the volume must be a number"));
    }
    Ok(volume.clamp(0.0, MAX_CUE_VOLUME))
}

/// TOML only has 64-bit floats, and a plain conversion turns 0.7 into 0.699999988079071.
fn shortest_decimal<S: Serializer>(value: &f32, s: S) -> Result<S::Ok, S::Error> {
    let decimal = value.to_string().parse().unwrap_or(f64::from(*value));
    s.serialize_f64(decimal)
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            input_device: "auto".into(),
            duck_percent: 99,
            cue_sounds: true,
            start_cue: "default".into(),
            stop_cue: "default".into(),
            cancel_cue: "default".into(),
            translate_cue: "default".into(),
            cue_volume: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    #[default]
    Paste,
    Clipboard,
    Stdout,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputConfig {
    pub mode: OutputMode,
    pub restore_clipboard: bool,
    pub restore_delay_ms: u64,
    pub abort_on_app_switch: bool,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            mode: OutputMode::Paste,
            restore_clipboard: true,
            restore_delay_ms: 350,
            abort_on_app_switch: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryConfig {
    pub enabled: bool,
    /// The oldest entries beyond this number are dropped. 0 keeps everything.
    pub max_entries: usize,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_entries: 10_000,
        }
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        Ok(ConfigFile::open(&paths::config_file())?.config)
    }

    /// The key that switches translation while recording, if translation is enabled and the key
    /// can work.
    pub fn translate_key(&self) -> Option<TranslateKey> {
        let key = self.translate.key;
        (self.translate.enabled && !key.conflicts_with(self.hotkey.key)).then_some(key)
    }

    /// Looks up a dotted key in the effective config. `Ok(None)` is a known key without a value.
    pub fn get(&self, key: &str) -> Result<Option<toml::Value>> {
        let root = toml::Value::try_from(self)?;
        let found = key
            .split('.')
            .try_fold(&root, |value, part| value.get(part));
        match found {
            Some(value) => Ok(Some(value.clone())),
            None if OPTIONAL_KEYS.contains(&key) => Ok(None),
            None => bail!("unknown config key `{key}` (see `rwave config show`)"),
        }
    }

    /// Effective config as TOML with secrets masked.
    pub fn to_masked_toml(&self) -> Result<String> {
        Ok(toml::to_string_pretty(&self.masked())?)
    }

    fn masked(&self) -> Self {
        let mut shown = self.clone();
        for secret in [&mut shown.asr.cloud.api_key, &mut shown.polish.api_key]
            .into_iter()
            .flatten()
        {
            secret.0 = mask(&secret.0);
        }
        shown
    }

    /// `to_masked_toml` for reading: values that differ from the defaults stand out.
    pub fn to_highlighted_toml(&self, theme: Theme) -> Result<String> {
        let shown = self.masked();
        let doc: DocumentMut = toml::to_string_pretty(&shown)?.parse()?;
        let highlighter = Highlighter {
            shown,
            defaults: Self::default(),
            theme,
        };
        let mut out = String::new();
        highlighter.table(&mut out, doc.as_table(), "")?;
        Ok(out)
    }
}

struct Highlighter {
    shown: Config,
    defaults: Config,
    theme: Theme,
}

impl Highlighter {
    fn table(&self, out: &mut String, table: &toml_edit::Table, prefix: &str) -> Result<()> {
        let theme = self.theme;
        for (key, item) in table {
            let path = format!("{prefix}{key}");
            if let Some(section) = item.as_table() {
                if !section.is_implicit() {
                    let gap = if out.is_empty() { "" } else { "\n" };
                    *out += &format!("{gap}{}\n", theme.primary(format!("[{path}]")));
                }
                self.table(out, section, &format!("{path}."))?;
                continue;
            }
            let value = item.to_string();
            let value = value.trim();
            *out += &if self.shown.get(&path)? == self.defaults.get(&path)? {
                let line = format!("{key} = {value} # default");
                format!("{}\n", theme.muted(line))
            } else {
                format!("{} = {}\n", theme.focus(key), theme.primary(value))
            };
        }
        Ok(())
    }
}

/// The config file as the user wrote it, next to its parsed meaning. Edits keep comments, and a
/// change that would make the file invalid is refused.
pub struct ConfigFile {
    doc: DocumentMut,
    pub config: Config,
}

impl ConfigFile {
    pub fn open(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Self::parse(&text).with_context(|| format!("invalid config {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        Ok(Self {
            config: toml::from_str(text)?,
            doc: text.parse()?,
        })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        paths::write_atomic(path, self.doc.to_string().as_bytes())
    }

    /// Sets a dotted key from command-line text. The text is read as a TOML value where that fits
    /// the key's type, else as a plain string, else as a comma-separated list.
    pub fn set(&mut self, key: &str, text: &str) -> Result<()> {
        let list: toml_edit::Array = text
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let candidates = [
            text.parse::<toml_edit::Value>().ok(),
            Some(text.into()),
            Some(list.into()),
        ];
        let mut first_error = None;
        for value in candidates.into_iter().flatten() {
            match self.with_value(key, value) {
                Ok(updated) => {
                    *self = updated;
                    return Ok(());
                }
                Err(e) => first_error = first_error.or(Some(e)),
            }
        }
        Err(first_error.expect("the string candidate is always tried"))
            .with_context(|| format!("cannot set `{key}`"))
    }

    /// Sets a dotted key to exactly this string, even if it looks like another TOML value.
    pub fn set_string(&mut self, key: &str, text: &str) -> Result<()> {
        *self = self
            .with_value(key, text.into())
            .with_context(|| format!("cannot set `{key}`"))?;
        Ok(())
    }

    fn with_value(&self, key: &str, mut value: toml_edit::Value) -> Result<Self> {
        let mut doc = self.doc.clone();
        let (parents, leaf) = split_key(key)?;
        let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
        for part in parents {
            table = table
                .entry(part)
                .or_insert_with(|| {
                    let mut t = toml_edit::Table::new();
                    t.set_implicit(true);
                    t.into()
                })
                .as_table_like_mut()
                .with_context(|| format!("`{part}` is not a section"))?;
        }
        match table.get_mut(leaf).and_then(|item| item.as_value_mut()) {
            Some(existing) => {
                *value.decor_mut() = existing.decor().clone();
                *existing = value;
            }
            None => {
                table.insert(leaf, toml_edit::Item::Value(value));
            }
        }
        Self::parse(&doc.to_string())
    }

    /// Removes a dotted key. Returns whether the file contained it.
    pub fn unset(&mut self, key: &str) -> Result<bool> {
        self.config.get(key)?;
        let (parents, leaf) = split_key(key)?;
        let mut doc = self.doc.clone();
        let mut table = doc.as_table_mut() as &mut dyn toml_edit::TableLike;
        for part in parents {
            match table.get_mut(part).and_then(|i| i.as_table_like_mut()) {
                Some(next) => table = next,
                None => return Ok(false),
            }
        }
        let removed = table.remove(leaf).is_some();
        *self = Self::parse(&doc.to_string())?;
        Ok(removed)
    }
}

fn split_key(key: &str) -> Result<(Vec<&str>, &str)> {
    let mut parts: Vec<&str> = key.split('.').collect();
    let leaf = parts.pop().unwrap_or_default();
    if leaf.is_empty() || parts.iter().any(|p| p.is_empty()) {
        bail!("malformed config key `{key}`");
    }
    Ok((parts, leaf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_documented_defaults() {
        let c = ConfigFile::parse("").unwrap().config;
        assert_eq!(c.asr.engine, EngineKind::TinyAsr);
        assert_eq!(c.asr.tinyasr.model, "zh");
        assert_eq!((c.asr.tinyasr.threads, c.asr.tinyasr.beam), (4, 4));
        assert_eq!(c.audio.duck_percent, 99);
        assert_eq!(c.hotkey.hold_threshold_ms, 400);
        assert_eq!(c.output.restore_delay_ms, 350);
        assert!(!c.polish.enabled);
    }

    #[test]
    fn set_save_and_load_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/config.toml");
        let mut f = ConfigFile::open(&path).unwrap();
        f.set("polish.enabled", "true").unwrap();
        f.set("asr.engine", "qwen3-asr").unwrap();
        f.set("polish.preset", "translate-en").unwrap();
        f.set("polish.glossary", "Tokio, TinyASR").unwrap();
        f.set("asr.cloud.model", "1.5").unwrap();
        f.save(&path).unwrap();

        let c = ConfigFile::open(&path).unwrap().config;
        assert!(c.polish.enabled);
        assert_eq!(c.asr.engine, EngineKind::Qwen3Asr);
        assert_eq!(c.polish.preset, PolishPreset::TranslateEn);
        assert_eq!(c.polish.glossary, ["Tokio", "TinyASR"]);
        assert_eq!(c.asr.cloud.model, "1.5");

        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn history_section_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut f = ConfigFile::open(&path).unwrap();
        assert_eq!(f.config.get("history.enabled").unwrap(), Some(true.into()));
        let max = f.config.get("history.max_entries").unwrap();
        assert_eq!(max, Some(10_000.into()));
        f.set("history.enabled", "false").unwrap();
        f.set("history.max_entries", "0").unwrap();
        assert!(f.set("history.max_entries", "-1").is_err());
        f.save(&path).unwrap();
        let saved = ConfigFile::open(&path).unwrap().config.history;
        let expected = HistoryConfig {
            enabled: false,
            max_entries: 0,
        };
        assert_eq!(saved, expected);
    }

    #[test]
    fn translation_is_off_until_enabled() {
        let mut f = ConfigFile::parse("").unwrap();
        assert!(!f.config.translate.enabled);
        assert_eq!(f.config.translate_key(), None);
        let value = |f: &ConfigFile, key| f.config.get(key).unwrap();
        assert_eq!(value(&f, "translate.key"), Some("right_shift".into()));
        let language = value(&f, "translate.target_language");
        assert_eq!(language, Some("English".into()));
        assert_eq!(value(&f, "translate.system_prompt"), None);

        f.set("translate.enabled", "true").unwrap();
        assert_eq!(f.config.translate_key(), Some(TranslateKey::RightShift));
        f.set("translate.key", "other_option").unwrap();
        assert_eq!(f.config.translate_key(), Some(TranslateKey::OtherOption));
        f.set("hotkey.key", "any_option").unwrap();
        assert_eq!(f.config.translate_key(), None);

        assert!(f.set("translate.key", "space").is_err());
        assert!(f.set_string("translate.target_language", " ").is_err());
        f.set("translate.system_prompt", "To French.").unwrap();
        let text = toml::to_string(&f.config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), f.config);
    }

    #[test]
    fn saving_keeps_a_symlinked_config() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles.toml");
        let link = dir.path().join("config.toml");
        std::fs::write(&real, "").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut f = ConfigFile::open(&link).unwrap();
        f.set("audio.cue_sounds", "false").unwrap();
        f.save(&link).unwrap();
        assert!(link.is_symlink());
        assert!(!ConfigFile::open(&real).unwrap().config.audio.cue_sounds);
    }

    #[test]
    fn edits_keep_comments() {
        let mut f = ConfigFile::parse("# mine\n[polish]\nenabled = false # later\n").unwrap();
        f.set("polish.enabled", "true").unwrap();
        assert_eq!(
            f.doc.to_string(),
            "# mine\n[polish]\nenabled = true # later\n"
        );
    }

    #[test]
    fn rejects_unknown_keys_and_wrong_types() {
        let mut f = ConfigFile::parse("").unwrap();
        for (key, value) in [
            ("polish.nope", "1"),
            ("nope", "1"),
            ("polish.enabled", "maybe"),
            ("asr.engine", "whisper"),
            ("polish..enabled", "true"),
            ("polish", "true"),
        ] {
            assert!(f.set(key, value).is_err(), "{key}={value}");
        }
        assert_eq!(f.config, Config::default());
        assert!(f.config.get("polish.nope").is_err());
        assert!(f.unset("polish.nope").is_err());
    }

    #[test]
    fn get_reads_nested_and_optional_keys() {
        let c = Config::default();
        assert_eq!(c.get("asr.tinyasr.beam").unwrap(), Some(4.into()));
        assert_eq!(c.get("polish.api_key").unwrap(), None);
    }

    #[test]
    fn local_engine_sections_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let defaults = Config::default();
        let cases = [
            ("asr.sensevoice.language", "yue", Some("auto".into())),
            ("asr.sensevoice.use_itn", "false", Some(true.into())),
            ("asr.sensevoice.threads", "2", Some(4.into())),
            ("asr.sensevoice.provider", "coreml", Some("cpu".into())),
            ("asr.sensevoice.model_dir", "/m/sv", None),
            ("asr.qwen3_asr.threads", "8", Some(4.into())),
            ("asr.qwen3_asr.provider", "coreml", Some("cpu".into())),
            ("asr.qwen3_asr.hotwords", "Tokio, 语音", None),
            ("asr.qwen3_asr.max_total_len", "1024", None),
            ("asr.qwen3_asr.max_new_tokens", "256", None),
            ("asr.qwen3_asr.model_dir", "/m/q3", None),
        ];
        for (key, text, default) in cases {
            assert_eq!(defaults.get(key).unwrap(), default, "{key}");
            let mut f = ConfigFile::open(&path).unwrap();
            f.set(key, text).unwrap();
            f.save(&path).unwrap();

            let mut f = ConfigFile::open(&path).unwrap();
            let value = f.config.get(key).unwrap().unwrap();
            let shown = value.as_str().map_or_else(|| value.to_string(), Into::into);
            assert_eq!(shown, text, "{key}");
            assert!(f.unset(key).unwrap(), "{key}");
            assert_eq!(f.config.get(key).unwrap(), default, "{key}");
        }
        let c = ConfigFile::open(&path).unwrap().config;
        assert_eq!(c.asr.sensevoice.model_dir, Some("/m/sv".into()));
        assert_eq!(c.asr.qwen3_asr.max_total_len, NonZeroU16::new(1024));
        assert_eq!(
            toml::from_str::<Config>(&toml::to_string(&c).unwrap()).unwrap(),
            c
        );
    }

    #[test]
    fn local_engine_limits_must_be_positive() {
        let mut f = ConfigFile::parse("").unwrap();
        assert!(f.set("asr.qwen3_asr.max_new_tokens", "0").is_err());
        assert!(f.set("asr.qwen3_asr.max_total_len", "-1").is_err());
        assert!(f.set("asr.sensevoice.threads", "-1").is_err());
        assert!(f.set("asr.sensevoice.nope", "1").is_err());
    }

    #[test]
    fn unset_restores_the_default() {
        let mut f = ConfigFile::parse("[audio]\nduck_percent = 40\n").unwrap();
        assert!(f.unset("audio.duck_percent").unwrap());
        assert_eq!(f.config.audio.duck_percent, 99);
        assert!(!f.unset("audio.duck_percent").unwrap());
    }

    #[test]
    fn duck_percent_is_clamped() {
        let mut f = ConfigFile::parse("").unwrap();
        f.set("audio.duck_percent", "250").unwrap();
        assert_eq!(f.config.audio.duck_percent, 100);
        f.set("audio.duck_percent", "-3").unwrap();
        assert_eq!(f.config.audio.duck_percent, 0);
    }

    #[test]
    fn highlighting_marks_defaults_and_keeps_the_content() {
        let mut f = ConfigFile::parse("").unwrap();
        f.set("hotkey.mode", "hold").unwrap();
        f.set("polish.system_prompt", "\"one\\n[two]\\nthree = 3\"")
            .unwrap();
        f.set("polish.glossary", "a, b").unwrap();
        f.set("polish.api_key", "sk-abcdefghijklmnop").unwrap();
        let shown = f
            .config
            .to_highlighted_toml(Theme { enabled: true })
            .unwrap();
        assert!(shown.contains("\x1b[38;5;81m\x1b[1mmode\x1b[0m = \x1b[38;5;39m\"hold\"\x1b[0m\n"));
        assert!(
            shown.contains("\x1b[38;5;67m\x1b[2mkey = \"right_option\" # default\x1b[0m\n"),
            "{shown}"
        );
        assert!(shown.contains("sk-****mnop") && !shown.contains("abcdef"));
        let plain = console::strip_ansi_codes(&shown).replace(" # default\n", "\n");
        assert_eq!(plain, f.config.to_masked_toml().unwrap());
    }

    #[test]
    fn cue_settings_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cases = [
            ("audio.start_cue", "Pop", "default"),
            ("audio.stop_cue", "~/Sounds/my stop.wav", "default"),
            ("audio.cancel_cue", "none", "default"),
            ("audio.translate_cue", "Tink", "default"),
            ("audio.cue_volume", "0.7", "1.0"),
        ];
        for (key, text, default) in cases {
            let show = |f: &ConfigFile| match f.config.get(key).unwrap().unwrap() {
                toml::Value::String(s) => s,
                other => other.to_string(),
            };
            let mut f = ConfigFile::open(&path).unwrap();
            assert_eq!(show(&f), default, "{key}");
            f.set(key, text).unwrap();
            f.save(&path).unwrap();
            let mut f = ConfigFile::open(&path).unwrap();
            assert_eq!(show(&f), text, "{key}");
            let text = toml::to_string(&f.config).unwrap();
            assert_eq!(toml::from_str::<Config>(&text).unwrap(), f.config);
            assert!(f.unset(key).unwrap());
            assert_eq!(show(&f), default, "{key}");
        }
    }

    #[test]
    fn cue_volume_is_clamped() {
        let mut f = ConfigFile::parse("").unwrap();
        for (text, volume) in [("9", 2.0), ("-1", 0.0), ("2", 2.0), ("0.25", 0.25)] {
            f.set("audio.cue_volume", text).unwrap();
            assert_eq!(f.config.audio.cue_volume, volume, "{text}");
        }
        assert!(f.set("audio.cue_volume", "nan").is_err());
        assert!(f.set("audio.cue_volume", "loud").is_err());
    }

    #[test]
    fn secrets_are_masked_everywhere() {
        let key = "sk-abcdefghijklmnop";
        let mut f = ConfigFile::parse("").unwrap();
        f.set("polish.api_key", key).unwrap();
        f.set("asr.cloud.api_key", "short").unwrap();
        let shown = f.config.to_masked_toml().unwrap();
        assert!(shown.contains("sk-****mnop"), "{shown}");
        assert!(!shown.contains(key) && !shown.contains("short"));
        let debug = format!("{:?}", f.config);
        assert!(!debug.contains(key) && !debug.contains("short"));
    }
}

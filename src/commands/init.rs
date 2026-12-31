use super::model;
use crate::catalog::{self, PACKS};
use crate::config::{ConfigFile, EngineKind};
use crate::paths;
use crate::secrets::{self, SecretSpec};
use anyhow::{Result, bail};
use dialoguer::{Confirm, Input, Password, Select};
use std::io::IsTerminal;

pub fn run() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwasr init` needs a terminal; use `rwasr config set` in scripts");
    }
    let path = paths::config_file();
    // Answers are written at the end, so leaving the wizard changes nothing.
    let mut file = ConfigFile::open(&path)?;

    let engine = [EngineKind::TinyAsr, EngineKind::Cloud][select(
        "Speech recognition",
        &[
            "TinyASR: local and private (SenseVoice and Qwen3-ASR come in Phase 2)",
            "Cloud: any OpenAI-compatible API",
        ],
        usize::from(file.config.asr.engine == EngineKind::Cloud),
    )?];
    file.set("asr.engine", engine.name())?;
    let mut to_pull = None;
    if engine == EngineKind::TinyAsr {
        let labels: Vec<String> = PACKS
            .iter()
            .map(|p| format!("{} ({} MB)", p.id, p.mb))
            .collect();
        let current = PACKS
            .iter()
            .position(|p| p.id == file.config.asr.tinyasr.model)
            .unwrap_or(0);
        let pack = &PACKS[select("Language model", &labels, current)?];
        file.set("asr.tinyasr.model", pack.id)?;
        let dir = paths::models_dir();
        let complete =
            pack.installed(&dir) && catalog::SUPPORT_FILES.iter().all(|f| dir.join(f).is_file());
        if !complete && confirm("Download it now?", true)? {
            to_pull = Some(pack);
        }
    } else {
        ask_api(&mut file, "asr.cloud", &secrets::CLOUD_ASR)?;
    }

    let polish = confirm(
        "Clean up transcripts with an LLM?",
        file.config.polish.enabled,
    )?;
    file.set("polish.enabled", &polish.to_string())?;
    if polish {
        ask_api(&mut file, "polish", &secrets::POLISH)?;
    }

    let keys = ["right_option", "left_option", "any_option"];
    let key = select(
        "Hotkey",
        &["Right Option", "Left Option", "Either Option"],
        file.config.hotkey.key as usize,
    )?;
    file.set("hotkey.key", keys[key])?;
    let modes = ["hybrid", "toggle", "hold"];
    let mode = select(
        "Hotkey mode",
        &[
            "Hybrid: tap to start/stop, or hold to talk",
            "Tap to start/stop",
            "Hold to talk",
        ],
        file.config.hotkey.mode as usize,
    )?;
    file.set("hotkey.mode", modes[mode])?;

    file.save(&path)?;
    eprintln!("saved {}", path.display());
    if let Some(pack) = to_pull {
        model::pull(pack, false)?;
    }
    eprintln!("next: `rwasr doctor` checks permissions, `rwasr listen` starts dictation");
    Ok(())
}

fn ask_api(file: &mut ConfigFile, section: &str, spec: &SecretSpec) -> Result<()> {
    for field in ["base_url", "model"] {
        let key = format!("{section}.{field}");
        let current = file.config.get(&key)?;
        let current = current
            .as_ref()
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let answer: String = Input::new()
            .with_prompt(&key)
            .default(current.to_owned())
            .interact_text()?;
        file.set(&key, &answer)?;
    }
    let env = format!(
        "Environment variable ({} or {})",
        spec.env, spec.fallback_env
    );
    let options = [
        "macOS Keychain",
        "Config file (plain text)",
        &*env,
        "Leave as it is",
    ];
    let choice = select("Where to keep the API key", &options, 0)?;
    if choice > 1 {
        return Ok(());
    }
    let secret = Password::new().with_prompt("API key").interact()?;
    if choice == 0 {
        secrets::keychain_set(spec.key, secret.trim())
    } else {
        file.set(spec.key, secret.trim())
    }
}

fn select<T: std::fmt::Display>(prompt: &str, items: &[T], default: usize) -> Result<usize> {
    Ok(Select::new()
        .with_prompt(prompt)
        .items(items)
        .default(default)
        .interact()?)
}

fn confirm(prompt: &str, default: bool) -> Result<bool> {
    Ok(Confirm::new()
        .with_prompt(prompt)
        .default(default)
        .interact()?)
}

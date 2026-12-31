use super::{confirm, model, permissions, sign};
use crate::asr;
use crate::catalog::{self, Model, PACKS, Pack};
use crate::codesign::IDENTITY;
use crate::config::{ConfigFile, EngineKind};
use crate::paths;
use crate::secrets::{self, SecretSpec};
use anyhow::{Context, Result, bail};
use dialoguer::{Input, Password, Select};
use std::io::IsTerminal;

pub fn run() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwasr init` needs a terminal; use `rwasr config set` in scripts");
    }
    let path = paths::config_file();
    // Answers are written at the end, so leaving the wizard changes nothing.
    let mut file = ConfigFile::open(&path)?;

    let engines: Vec<_> = [
        (
            EngineKind::TinyAsr,
            "TinyASR: local, small, one model per language group",
        ),
        (
            EngineKind::SenseVoice,
            "SenseVoice-Small: local, fast; Chinese, Cantonese, English, Japanese, Korean",
        ),
        (
            EngineKind::Qwen3Asr,
            "Qwen3-ASR-0.6B: local, most accurate, slower; many languages",
        ),
        (EngineKind::Cloud, "Cloud: any OpenAI-compatible API"),
    ]
    .into_iter()
    .filter(|(engine, _)| asr::built_in(*engine))
    .collect();
    let labels: Vec<_> = engines.iter().map(|(_, label)| label).collect();
    let current = engines
        .iter()
        .position(|(engine, _)| *engine == file.config.asr.engine)
        .unwrap_or(0);
    let engine = engines[select("Speech recognition", &labels, current)?].0;
    file.set("asr.engine", engine.name())?;
    let model = match engine {
        EngineKind::TinyAsr => Some(Model::Pack(choose_pack(&mut file)?)),
        EngineKind::SenseVoice => Some(Model::Bundle(&catalog::SENSEVOICE)),
        EngineKind::Qwen3Asr => Some(Model::Bundle(&catalog::QWEN3_ASR)),
        EngineKind::Cloud => {
            ask_api(&mut file, "asr.cloud", &secrets::CLOUD_ASR)?;
            None
        }
    };
    let mut to_pull = None;
    if let Some(model) = model.filter(|m| !m.ready(&paths::models_dir())) {
        let question = format!("Download it now ({} MB)?", model.mb());
        if confirm(&question, true)? {
            to_pull = Some(model);
        }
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
    if let Some(model) = to_pull {
        model::pull(model, false)?;
    }
    if confirm(
        "Sign rwasr with a local certificate and set up missing macOS permissions now?",
        true,
    )? {
        // The answers are saved, so neither step may fail the wizard.
        let bin = std::env::current_exe().context("finding this executable")?;
        if let Err(e) = sign::sign(&bin, IDENTITY) {
            tracing::warn!("not signed: {e:#}");
        }
        if let Err(e) = permissions::for_terminal(&file.config, false) {
            tracing::warn!("{e:#}");
        }
    }
    eprintln!(
        "next: `rwasr doctor` checks permissions, `rwasr listen` starts dictation, \
         `rwasr service install` keeps it running in the background"
    );
    Ok(())
}

fn choose_pack(file: &mut ConfigFile) -> Result<&'static Pack> {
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
    Ok(pack)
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

use super::{confirm, model, permissions, sign};
use crate::asr;
use crate::audio::cue::{self, Cue, CueSpec};
use crate::catalog::{self, Model, PACKS, Pack};
use crate::codesign::IDENTITY;
use crate::config::{ConfigFile, EngineKind};
use crate::paths;
use crate::secrets::{self, SecretSpec};
use crate::service::Service;
use crate::theme::{self, Theme};
use anyhow::{Context, Result, bail};
use dialoguer::{Input, Password, Select};
use std::fmt::Display;
use std::io::IsTerminal;
use std::path::PathBuf;

pub fn run() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwasr init` needs a terminal; use `rwasr config set` in scripts");
    }
    let path = paths::config_file();
    // Answers are written at the end, so leaving the wizard changes nothing.
    let mut file = ConfigFile::open(&path)?;
    let theme = Theme::stderr();
    eprintln!(
        "{}  {}",
        theme.focus("rwasr setup"),
        theme.secondary("nothing is saved before the last question")
    );
    section(
        theme.focus("1. Minimal required setup"),
        theme.focus("REQUIRED"),
        "engine, model and hotkey are all you need to start dictating",
    );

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
    let model: Option<Model> = match engine {
        EngineKind::TinyAsr => Some(Model::Pack(choose_pack(&mut file)?)),
        EngineKind::SenseVoice => Some(Model::Bundle(&catalog::SENSEVOICE)),
        EngineKind::Qwen3Asr => Some(Model::Bundle(&catalog::QWEN3_ASR)),
        EngineKind::Cloud => {
            ask_api(&mut file, "asr.cloud", &secrets::CLOUD_ASR)?;
            None
        }
    };
    let mut to_pull = None;
    if let Some(model) = model.filter(|m: &Model| !m.ready(&paths::models_dir())) {
        let question = format!("Download it now ({} MB)?", model.mb());
        if confirm(&question, true)? {
            to_pull = Some(model);
        }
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

    section(
        theme.secondary("2. Optional enhancements"),
        theme.secondary("optional"),
        "press Enter to accept the defaults",
    );
    step("LLM polish");
    let polish = confirm(
        "Clean up transcripts with an LLM?",
        file.config.polish.enabled,
    )?;
    file.set("polish.enabled", &polish.to_string())?;
    if polish {
        ask_api(&mut file, "polish", &secrets::POLISH)?;
    }

    step("Cue sounds");
    choose_cues(&mut file)?;

    step("Login auto-start");
    let service = Service::current();
    let autostart = confirm(
        "Run dictation in the background and start it at login?",
        service.autostart().ok().flatten().unwrap_or(true),
    )?;

    step("Code signing & permissions");
    let guided = confirm(
        "Sign rwasr with a local certificate and set up missing macOS permissions now?",
        true,
    )?;

    file.save(&path)?;
    eprintln!("\nsaved {}", path.display());
    if let Some(model) = to_pull {
        model::pull(model, false)?;
    }
    // The answers are saved, so none of these steps may fail the wizard.
    let bin = std::env::current_exe().context("finding this executable")?;
    if guided {
        if let Err(e) = sign::sign(&bin, IDENTITY) {
            tracing::warn!("not signed: {e:#}");
        }
        if let Err(e) = permissions::for_terminal(&file.config, false) {
            tracing::warn!("{e:#}");
        }
    }
    let ready = model.is_none_or(|m| m.ready(&paths::models_dir()));
    let start = guided && ready;
    if let Err(e) = apply_autostart(&service, bin, autostart, start) {
        tracing::warn!("login auto-start: {e:#}");
    }

    let mut next = Vec::new();
    if let (Some(model), false) = (model, ready) {
        let command = format!("rwasr model pull {}", model.id());
        next.push((command, "download the model"));
    }
    next.push((
        "rwasr doctor".into(),
        "check permissions, devices and models",
    ));
    next.push(match (autostart, start) {
        (true, true) => ("rwasr service status".into(), "see the running service"),
        (true, false) => (
            "rwasr service restart".into(),
            "start dictation in the background",
        ),
        (false, _) => ("rwasr listen".into(), "start dictation in this terminal"),
    });
    eprintln!("\n{}", theme.focus("Next"));
    for (command, about) in next {
        eprintln!("  {:<34} {}", theme.focus(command), theme.secondary(about));
    }
    Ok(())
}

fn section(title: impl Display, tag: impl Display, hint: &str) {
    let theme = Theme::stderr();
    eprintln!("\n{}", theme.muted("─".repeat(60)));
    eprintln!("{title}  {tag}  {}", theme.secondary(hint));
}

fn step(name: &str) {
    eprintln!("\n{}", Theme::stderr().secondary(name));
}

/// An unfinished setup is only written, not started: launchd would keep restarting it.
fn apply_autostart(service: &Service, bin: PathBuf, on: bool, start: bool) -> Result<()> {
    if on {
        return super::service::install(service, bin, start, true);
    }
    if service.autostart()? == Some(true) {
        service.set_autostart(false)?;
        eprintln!("the installed service no longer starts at login");
    }
    Ok(())
}

fn choose_cues(file: &mut ConfigFile) -> Result<()> {
    let on = confirm(
        "Play sounds for start, stop and cancel?",
        file.config.audio.cue_sounds,
    )?;
    file.set("audio.cue_sounds", &on.to_string())?;
    if !on {
        return Ok(());
    }
    let sounds = cue::system_sounds();
    let mut labels = vec![
        "default (built-in chime)".to_owned(),
        "none (silent)".to_owned(),
    ];
    labels.extend(sounds.iter().map(|s| s.name.clone()));
    labels.push("Custom audio file...".into());
    for cue in Cue::ALL {
        let configured = cue.configured(&file.config.audio).to_owned();
        let current = CueSpec::parse(&configured).unwrap_or(CueSpec::Default);
        let position = match &current {
            CueSpec::Default => 0,
            CueSpec::Silent => 1,
            CueSpec::System(sound) => {
                2 + sounds.iter().position(|s| s == sound).unwrap_or_default()
            }
            CueSpec::File(_) => labels.len() - 1,
        };
        let spec = match select(&format!("Sound for {}", cue.name()), &labels, position)? {
            0 => CueSpec::Default,
            1 => CueSpec::Silent,
            i => match sounds.get(i - 2) {
                Some(sound) => CueSpec::System(sound.clone()),
                None => ask_file(&current)?,
            },
        };
        if spec != current
            && let Err(e) = cue::play_spec(&spec, cue, file.config.audio.cue_volume)
        {
            tracing::warn!("cannot play it: {e:#}");
        }
        file.set_string(&cue.config_key(), &spec.to_config()?)?;
    }
    Ok(())
}

fn ask_file(current: &CueSpec) -> Result<CueSpec> {
    let prompts = theme::prompts();
    let mut input = Input::<String>::with_theme(&prompts)
        .with_prompt("Audio file (~/ is supported)")
        .validate_with(|text: &String| {
            CueSpec::parse(text)
                .and_then(|spec| cue::check(&spec))
                .map_err(|e| format!("{e:#}"))
        });
    if let CueSpec::File(path) = current {
        input = input.default(path.clone());
    }
    // Reads a plain line: `interact_text` loses characters of a pasted path.
    CueSpec::parse(&input.interact()?)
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
        let answer: String = Input::with_theme(&theme::prompts())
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
    let secret = Password::with_theme(&theme::prompts())
        .with_prompt("API key")
        .interact()?;
    if choice == 0 {
        secrets::keychain_set(spec.key, secret.trim())
    } else {
        file.set(spec.key, secret.trim())
    }
}

fn select<T: Display>(prompt: &str, items: &[T], default: usize) -> Result<usize> {
    Ok(Select::with_theme(&theme::prompts())
        .with_prompt(prompt)
        .items(items)
        .default(default)
        .interact()?)
}

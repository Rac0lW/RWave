use super::{api_key, confirm, model, permissions, polish, print_next, select, sign, translate};
use crate::asr;
use crate::audio::cue::{self, Cue, CueSpec};
use crate::catalog::{self, Model, PACKS, Pack};
use crate::codesign::IDENTITY;
use crate::config::{ConfigFile, EngineKind};
use crate::secrets;
use crate::service::Service;
use crate::theme::{self, NextStep, Theme};
use crate::{paths, providers};
use anyhow::{Context, Result, bail};
use dialoguer::Input;
use std::io::IsTerminal;
use std::path::PathBuf;

pub fn run() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwave init` needs a terminal; use `rwave config set` in scripts");
    }
    let path = paths::config_file();
    // Answers are written at the end, so leaving the wizard changes nothing.
    let mut file = ConfigFile::open(&path)?;
    let theme = Theme::stderr();
    eprintln!(
        "{}  {}",
        theme.focus("rwave setup"),
        theme.secondary("nothing is saved before the last question")
    );
    for (i, (title, about, required)) in STEPS.into_iter().enumerate() {
        let line = format!("{title:<28} {:<9} {about}", tag(required));
        eprintln!("{}", theme.step(i, line));
    }
    header(0);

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
    let mut keychain = Vec::new();
    let model: Option<Model> = match engine {
        EngineKind::TinyAsr => Some(Model::Pack(choose_pack(&mut file)?)),
        EngineKind::SenseVoice => Some(Model::Bundle(&catalog::SENSEVOICE)),
        EngineKind::Qwen3Asr => Some(Model::Bundle(&catalog::QWEN3_ASR)),
        EngineKind::Cloud => {
            let cloud = file.config.asr.cloud.clone();
            polish::ask_endpoint(&mut file, "asr.cloud", &cloud.base_url, &cloud.model)?;
            let change = api_key::ask(&mut file, &secrets::CLOUD_ASR, &cloud.base_url)?;
            keychain.push((&secrets::CLOUD_ASR, change));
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

    header(1);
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

    header(2);
    let detected = providers::detect_in_env();
    if !detected.is_empty() {
        let found: Vec<_> = detected
            .iter()
            .map(|d| format!("{} ({})", d.provider.env, d.preview))
            .collect();
        let hint = format!("detected in this shell: {}", found.join(", "));
        eprintln!("{}", theme.secondary(hint));
    }
    let enabled = confirm(
        "Clean up transcripts with an LLM?",
        file.config.polish.enabled,
    )?;
    if enabled {
        let change = polish::ask(&mut file, |current, total, title| {
            let title = format!("{title} ({current}/{total})");
            eprintln!("{}", theme.secondary(title));
        })?;
        keychain.push((&secrets::POLISH, change));
    } else {
        file.set("polish.enabled", "false")?;
    }

    header(3);
    let wanted = confirm(
        "Translate on demand, with an extra key while recording?",
        file.config.translate.enabled,
    )?;
    if wanted {
        translate::ask_language(&mut file)?;
        translate::ask_key(&mut file)?;
        if enabled {
            eprintln!(
                "{}",
                theme.secondary("translation uses the provider and key chosen for polish")
            );
        } else {
            let change = translate::ask_llm(&mut file, |title| {
                eprintln!("{}", theme.secondary(title));
            })?;
            keychain.push((&secrets::POLISH, change));
        }
    }
    file.set("translate.enabled", &wanted.to_string())?;

    header(4);
    choose_cues(&mut file)?;

    header(5);
    let service = Service::current();
    let autostart = confirm(
        "Run dictation in the background and start it at login?",
        service.autostart().ok().flatten().unwrap_or(true),
    )?;

    header(6);
    let guided = confirm(
        "Sign rwave with a local certificate and set up missing macOS permissions now?",
        true,
    )?;

    file.save(&path)?;
    eprintln!("\nsaved {}", path.display());
    for (spec, change) in &keychain {
        if let Err(e) = change.apply(spec) {
            tracing::warn!(
                "{e:#}; `rwave config set --keychain {}` tries again",
                spec.key
            );
        }
    }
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

    let mut next: Vec<NextStep> = Vec::new();
    if let (Some(model), false) = (model, ready) {
        let command = format!("rwave model pull {}", model.id());
        next.push((command, "download the model"));
    }
    next.push((
        "rwave doctor".into(),
        "check permissions, devices and models",
    ));
    next.push(match (autostart, start) {
        (true, true) => ("rwave service status".into(), "see the running service"),
        (true, false) => (
            "rwave service restart".into(),
            "start dictation in the background",
        ),
        (false, _) => ("rwave listen".into(), "start dictation in this terminal"),
    });
    print_next(&next);
    Ok(())
}

const STEPS: [(&str, &str, bool); 7] = [
    ("Speech recognition", "engine and model", true),
    ("Hotkey", "key and mode", true),
    ("LLM polish", "provider, API key and style", false),
    ("Translation", "on demand, with an extra key", false),
    ("Cue sounds", "start, stop and cancel", false),
    ("Login auto-start", "the background service", false),
    (
        "Code signing & permissions",
        "macOS access that lasts",
        false,
    ),
];

fn tag(required: bool) -> &'static str {
    if required { "required" } else { "optional" }
}

fn header(step: usize) {
    let (title, _, required) = STEPS[step];
    let line = Theme::stderr().step_header(step + 1, STEPS.len(), title, tag(required));
    eprintln!("\n{line}");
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
    let on = confirm("Play sounds while dictating?", file.config.audio.cue_sounds)?;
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
    let translate = file.config.translate.enabled;
    for cue in Cue::ALL {
        if cue == Cue::Translate && !translate {
            continue;
        }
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

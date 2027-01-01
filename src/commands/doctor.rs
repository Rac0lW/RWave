use super::{polish, translate};
use crate::asr::AsrError;
use crate::audio::capture;
use crate::audio::duck::{self, Output, Recovery};
use crate::catalog::{self, Model, SUPPORT_FILES};
use crate::codesign;
use crate::config::{Config, EngineKind, OutputMode};
use crate::http::{self, Api};
use crate::platform::macos::audio_output::OutputDevice;
use crate::platform::macos::permissions::{self, MicrophoneAccess};
use crate::secrets::{self, SecretSpec};
use crate::service::Service;
use crate::theme::{NextStep, Theme};
use crate::{asr, ipc, paths, providers};
use anyhow::{Context, Result};
use std::process::ExitCode;
use std::time::Duration;

struct Report {
    theme: Theme,
    /// What repairs the failures, and the warnings.
    failures: Vec<Option<NextStep>>,
    warnings: Vec<Option<NextStep>>,
}

impl Report {
    fn ok(&self, name: &str, detail: impl std::fmt::Display) {
        let t = self.theme;
        println!(
            "  {}    {:<17} {}",
            t.ok("ok"),
            t.primary(name),
            t.muted(detail)
        );
    }
    fn warn(&mut self, name: &str, detail: impl std::fmt::Display, fix: Option<NextStep>) {
        let t = self.theme;
        println!("  {}  {:<17} {detail}", t.warn("warn"), t.focus(name));
        self.warnings.push(fix);
    }
    fn fail(&mut self, name: &str, detail: impl std::fmt::Display, fix: Option<NextStep>) {
        let t = self.theme;
        println!("  {}  {:<17} {detail}", t.err("FAIL"), t.focus(name));
        self.failures.push(fix);
    }

    /// Repairs of failures first, each command once.
    fn next_steps(&self) -> Vec<NextStep> {
        let mut steps: Vec<NextStep> = Vec::new();
        for step in self.failures.iter().chain(&self.warnings).flatten() {
            if !steps.iter().any(|(command, _)| *command == step.0) {
                steps.push(step.clone());
            }
        }
        steps
    }
}

fn fix(command: impl Into<String>, about: &'static str) -> Option<NextStep> {
    Some((command.into(), about))
}

/// Exits non-zero if something rwasr cannot work without is broken.
pub fn run(check_api: bool) -> Result<ExitCode> {
    let mut report = Report {
        theme: Theme::stdout(),
        failures: Vec::new(),
        warnings: Vec::new(),
    };
    let path = paths::config_file();
    let config = match Config::load() {
        Ok(config) if path.exists() => {
            report.ok("Config", path.display());
            config
        }
        Ok(config) => {
            report.ok(
                "Config",
                "defaults (no config file; `rwasr init` creates one)",
            );
            config
        }
        Err(e) => {
            report.fail(
                "Config",
                format!("{e:#}"),
                fix("rwasr config edit", "repair the config file"),
            );
            Config::default()
        }
    };
    permissions(&config, &mut report);
    code_signature(&mut report);
    audio(&config, &mut report);
    engine(&config, &mut report);
    daemon(&mut report);
    polish_setup(&config, &mut report);
    translate_setup(&config, &mut report);
    if check_api {
        apis(&config, &mut report);
    }
    let next = report.next_steps();
    print!("{}", report.theme.checklist("Next steps", &next));
    Ok(if report.failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn permissions(config: &Config, report: &mut Report) {
    let allow = || {
        fix(
            "rwasr permissions",
            "allow what is missing for this terminal",
        )
    };
    match permissions::microphone_access() {
        MicrophoneAccess::Granted => report.ok("Microphone", "allowed"),
        MicrophoneAccess::NotAskedYet => {
            report.warn("Microphone", "macOS will ask on the first recording", None);
        }
        MicrophoneAccess::Blocked => {
            report.warn("Microphone", "denied for this terminal", allow());
        }
    }
    if permissions::input_monitoring_granted() {
        report.ok("Input Monitoring", "allowed");
    } else {
        report.warn(
            "Input Monitoring",
            "missing for this terminal, `listen` needs it",
            allow(),
        );
    }
    if permissions::accessibility_granted() {
        report.ok("Accessibility", "allowed");
    } else if config.output.mode == OutputMode::Paste {
        report.warn(
            "Accessibility",
            "missing for this terminal, pasting needs it",
            allow(),
        );
    } else {
        report.ok(
            "Accessibility",
            "missing, but not needed for this output mode",
        );
    }
    if permissions::secure_input_active() {
        report.warn(
            "Secure Input",
            "active: hotkeys and pasting are blocked until the password prompt closes",
            None,
        );
    } else {
        report.ok("Secure Input", "inactive");
    }
}

fn code_signature(report: &mut Report) {
    let signature = std::env::current_exe()
        .map_err(Into::into)
        .and_then(|bin| codesign::inspect(&bin));
    match signature {
        Ok(signature) if signature.survives_rebuilds() => report.ok("Code signature", signature),
        Ok(signature) => report.warn(
            "Code signature",
            format!("{signature}: the service loses its permissions with every rebuild"),
            fix("rwasr sign", "keep permissions across rebuilds"),
        ),
        Err(e) => report.warn("Code signature", format!("{e:#}"), None),
    }
}

fn audio(config: &Config, report: &mut Report) {
    match capture::select_input(&config.audio.input_device) {
        Ok(device) => report.ok("Input device", capture::device_name(&device)),
        Err(e) => report.fail("Input device", format!("{e:#}"), None),
    }
    match duck::recover_stale() {
        Recovery::Nothing => report.ok("Ducking state", "clean"),
        Recovery::Restored => report.ok("Ducking state", "restored volume after an unclean exit"),
        Recovery::UserChanged => {
            report.ok("Ducking state", "cleared; the volume was changed since");
        }
        Recovery::DeviceMissing => report.warn(
            "Ducking state",
            "a disconnected device is still ducked; reconnect it and run this again",
            None,
        ),
        Recovery::Failed => {
            let path = duck::state_path();
            report.warn(
                "Ducking state",
                format!("cannot restore, see {}", path.display()),
                None,
            );
        }
    }
    match OutputDevice::default_output() {
        Ok(device) => match (device.volume(), device.muted()) {
            (Some(v), _) => {
                report.ok(
                    "Output device",
                    format!("volume control, now at {:.0}%", v * 100.0),
                );
            }
            (None, Some(_)) => report.ok("Output device", "no volume control, will mute instead"),
            (None, None) => report.warn(
                "Output device",
                "no volume control, ducking is skipped",
                None,
            ),
        },
        Err(e) => report.warn("Output device", format!("{e:#}"), None),
    }
}

fn engine(config: &Config, report: &mut Report) {
    let dir = paths::models_dir();
    let installed: Vec<_> = Model::all().filter(|m| m.installed(&dir)).collect();
    if !installed.is_empty() {
        let ids: Vec<_> = installed.iter().map(|m| m.id()).collect();
        report.ok("Models", ids.join(", "));
    }
    if let Some(pack) = installed.iter().find(|m| matches!(m, Model::Pack(_))) {
        for file in SUPPORT_FILES.iter().filter(|f| !dir.join(f).is_file()) {
            report.warn(
                "Models",
                format!("{file} is missing; pulling any TinyASR model gets it"),
                pull(pack.id()),
            );
        }
    }
    let kind = config.asr.engine;
    match asr::create(config) {
        Ok(_) if kind == EngineKind::TinyAsr => {
            let model = &config.asr.tinyasr.model;
            let langs = catalog::find(model).map_or(0, |p| p.langs().count());
            report.ok(
                "ASR engine",
                format!("tinyasr, `{model}` loads ({langs} languages)"),
            );
        }
        Ok(_) => report.ok("ASR engine", kind.name()),
        Err(e) => {
            let fix = match e.downcast_ref() {
                Some(AsrError::ModelMissing(id)) if Model::find(id).is_some() => pull(id),
                _ if kind == EngineKind::Cloud => store_cloud_key(),
                _ => None,
            };
            report.fail("ASR engine", format!("{e:#}"), fix);
        }
    }
}

fn pull(id: &str) -> Option<NextStep> {
    fix(format!("rwasr model pull {id}"), "download the model")
}

fn store_cloud_key() -> Option<NextStep> {
    fix(
        "rwasr config set --keychain asr.cloud.api_key",
        "store the cloud ASR key",
    )
}

/// Says nothing about a service that is not installed: it is optional.
fn daemon(report: &mut Report) {
    let service = Service::current();
    let restart = || {
        let installed = service.plist().is_file();
        installed.then(|| {
            (
                "rwasr service restart".into(),
                "start the background service anew",
            )
        })
    };
    match ipc::request(&ipc::socket_path(), ipc::Command::Status) {
        Ok(Some(reply)) => report.ok("Daemon", reply),
        Ok(None) => report.ok("Daemon", "not running"),
        Err(e) => report.warn("Daemon", format!("{e:#}"), restart()),
    }
    match service.status() {
        Ok(status) if status.installed || status.job.is_some() => {
            report.ok("LaunchAgent", status);
        }
        Ok(_) => {}
        Err(e) => report.warn("LaunchAgent", format!("{e:#}"), restart()),
    }
}

fn polish_setup(config: &Config, report: &mut Report) {
    let polish = &config.polish;
    if !polish.enabled {
        let detected = providers::detect_in_env();
        if detected.is_empty() {
            return report.ok("Polish", "off");
        }
        let found: Vec<_> = detected.iter().map(|d| d.provider.env).collect();
        let found = found.join(", ");
        return report.ok(
            "Polish",
            format!("off; {found} detected in this shell, `rwasr polish setup` can use it"),
        );
    }
    let target = format!("on, `{}` at {}", polish.model, polish.base_url);
    if polish::lacks_key(config) {
        report.warn(
            "Polish",
            format!("{target}, but no API key was found"),
            Some(polish::setup_step("choose a provider and store its key")),
        );
        return;
    }
    match secrets::resolve(&secrets::POLISH, config) {
        Some((_, source)) => report.ok("Polish", format!("{target}, key from {source}")),
        None => report.ok("Polish", format!("{target}, without a key")),
    }
}

fn translate_setup(config: &Config, report: &mut Report) {
    let translate = &config.translate;
    if !translate.enabled {
        return report.ok("Translate", "off");
    }
    let target = format!("on, {}, {}", translate.key.name(), translate.direction());
    if polish::lacks_key(config) {
        return report.warn(
            "Translate",
            format!("{target}, but no API key was found"),
            Some(translate::setup_step("choose a provider and store its key")),
        );
    }
    if translate.key.conflicts_with(config.hotkey.key) {
        return report.warn(
            "Translate",
            translate::NO_OTHER_OPTION,
            Some(translate::setup_step("choose another translate key")),
        );
    }
    match secrets::resolve(&secrets::POLISH, config) {
        Some((_, source)) => report.ok("Translate", format!("{target}, key from {source}")),
        None => report.ok("Translate", format!("{target}, without a key")),
    }
}

fn apis(config: &Config, report: &mut Report) {
    let cloud = &config.asr.cloud;
    if config.asr.engine == EngineKind::Cloud {
        let result = probe(&secrets::CLOUD_ASR, config);
        record_probe(
            "Cloud ASR API",
            &cloud.base_url,
            result,
            store_cloud_key(),
            report,
        );
    } else {
        report.ok("Cloud ASR API", "not used by the current engine");
    }
    let about = "check the provider, model and key";
    let (name, fix) = match (config.polish.enabled, config.translate.enabled) {
        (false, false) => return report.ok("Polish API", "polish is disabled"),
        (true, false) => ("Polish API", polish::setup_step(about)),
        (false, true) => ("Translate API", translate::setup_step(about)),
        // They share one endpoint and key.
        (true, true) => ("LLM API", polish::setup_step(about)),
    };
    let result = probe(&secrets::POLISH, config);
    record_probe(name, &config.polish.base_url, result, Some(fix), report);
}

fn probe(spec: &SecretSpec, config: &Config) -> Result<()> {
    let (base_url, _) = (spec.endpoint)(config);
    let key = secrets::resolve(spec, config).map(|(key, _)| key);
    let api = Api::new(base_url, key, Duration::from_secs(10))?;
    http::send(api.get("/models"))
        .context("GET /models")
        .map(drop)
}

fn record_probe(
    name: &str,
    url: &str,
    result: Result<()>,
    fix: Option<NextStep>,
    report: &mut Report,
) {
    match result {
        Ok(()) => report.ok(name, format!("{url} answers and accepts the key")),
        Err(e) => report.fail(name, format!("{url}: {e:#}"), fix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_steps_repair_failures_first_and_repeat_nothing() {
        let mut report = Report {
            theme: Theme { enabled: false },
            failures: Vec::new(),
            warnings: Vec::new(),
        };
        report.warn("a", "", fix("rwasr permissions", "x"));
        report.warn("b", "", None);
        report.warn("c", "", fix("rwasr permissions", "x"));
        report.warn("d", "", fix("rwasr sign", "x"));
        report.fail("e", "", fix("rwasr model pull zh", "x"));
        let commands: Vec<_> = report.next_steps().into_iter().map(|(c, _)| c).collect();
        assert_eq!(
            commands,
            ["rwasr model pull zh", "rwasr permissions", "rwasr sign"]
        );
    }
}

use crate::audio::capture;
use crate::audio::duck::{self, Output, Recovery};
use crate::catalog::{self, Model, SUPPORT_FILES};
use crate::codesign;
use crate::config::{Config, EngineKind, OutputMode, Secret};
use crate::http::{self, Api};
use crate::platform::macos::audio_output::OutputDevice;
use crate::platform::macos::permissions::{self, MicrophoneAccess};
use crate::secrets::{self, SecretSpec};
use crate::service::Service;
use crate::theme::Theme;
use crate::{asr, ipc, paths};
use anyhow::{Context, Result};
use std::process::ExitCode;
use std::time::Duration;

struct Report {
    failed: bool,
    theme: Theme,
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
    fn warn(&self, name: &str, detail: impl std::fmt::Display) {
        let t = self.theme;
        println!("  {}  {:<17} {detail}", t.warn("warn"), t.focus(name));
    }
    fn fail(&mut self, name: &str, detail: impl std::fmt::Display) {
        let t = self.theme;
        println!("  {}  {:<17} {detail}", t.err("FAIL"), t.focus(name));
        self.failed = true;
    }
}

/// Exits non-zero if something rwasr cannot work without is broken.
pub fn run(check_api: bool) -> Result<ExitCode> {
    let mut report = Report {
        failed: false,
        theme: Theme::stdout(),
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
            report.fail("Config", format!("{e:#}"));
            Config::default()
        }
    };
    permissions(&config, &report);
    code_signature(&report);
    audio(&config, &mut report);
    engine(&config, &mut report);
    daemon(&report);
    if check_api {
        apis(&config, &mut report);
    }
    Ok(if report.failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn permissions(config: &Config, report: &Report) {
    match permissions::microphone_access() {
        MicrophoneAccess::Granted => report.ok("Microphone", "allowed"),
        MicrophoneAccess::NotAskedYet => {
            report.warn("Microphone", "macOS will ask on the first recording");
        }
        MicrophoneAccess::Blocked => {
            report.warn(
                "Microphone",
                "denied for this terminal; run `rwasr permissions`",
            );
        }
    }
    if permissions::input_monitoring_granted() {
        report.ok("Input Monitoring", "allowed");
    } else {
        report.warn(
            "Input Monitoring",
            "missing for this terminal, `listen` needs it; run `rwasr permissions`",
        );
    }
    if permissions::accessibility_granted() {
        report.ok("Accessibility", "allowed");
    } else if config.output.mode == OutputMode::Paste {
        report.warn(
            "Accessibility",
            "missing for this terminal, pasting needs it; run `rwasr permissions`",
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
        );
    } else {
        report.ok("Secure Input", "inactive");
    }
}

fn code_signature(report: &Report) {
    let signature = std::env::current_exe()
        .map_err(Into::into)
        .and_then(|bin| codesign::inspect(&bin));
    match signature {
        Ok(signature) if signature.survives_rebuilds() => report.ok("Code signature", signature),
        Ok(signature) => report.warn(
            "Code signature",
            format!("{signature}: the service loses its permissions with every rebuild; run `rwasr sign`"),
        ),
        Err(e) => report.warn("Code signature", format!("{e:#}")),
    }
}

fn audio(config: &Config, report: &mut Report) {
    match capture::select_input(&config.audio.input_device) {
        Ok(device) => report.ok("Input device", capture::device_name(&device)),
        Err(e) => report.fail("Input device", format!("{e:#}")),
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
        ),
        Recovery::Failed => {
            let path = duck::state_path();
            report.warn(
                "Ducking state",
                format!("cannot restore, see {}", path.display()),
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
            (None, None) => report.warn("Output device", "no volume control, ducking is skipped"),
        },
        Err(e) => report.warn("Output device", format!("{e:#}")),
    }
}

fn engine(config: &Config, report: &mut Report) {
    let dir = paths::models_dir();
    let installed: Vec<_> = Model::all().filter(|m| m.installed(&dir)).collect();
    if !installed.is_empty() {
        let ids: Vec<_> = installed.iter().map(|m| m.id()).collect();
        report.ok("Models", ids.join(", "));
    }
    if installed.iter().any(|m| matches!(m, Model::Pack(_))) {
        for file in SUPPORT_FILES.iter().filter(|f| !dir.join(f).is_file()) {
            report.warn(
                "Models",
                format!("{file} is missing; pull any TinyASR model to get it"),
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
        Err(e) => report.fail("ASR engine", format!("{e:#}")),
    }
}

/// Says nothing about a service that is not installed: it is optional.
fn daemon(report: &Report) {
    match ipc::request(&ipc::socket_path(), ipc::Command::Status) {
        Ok(Some(reply)) => report.ok("Daemon", reply),
        Ok(None) => report.ok("Daemon", "not running"),
        Err(e) => report.warn("Daemon", format!("{e:#}")),
    }
    let service = Service::current();
    match service.status() {
        Ok(status) if status.installed || status.job.is_some() => {
            report.ok("LaunchAgent", status);
        }
        Ok(_) => {}
        Err(e) => report.warn("LaunchAgent", format!("{e:#}")),
    }
}

fn apis(config: &Config, report: &mut Report) {
    let cloud = &config.asr.cloud;
    if config.asr.engine == EngineKind::Cloud {
        let result = probe(&cloud.base_url, &secrets::CLOUD_ASR, cloud.api_key.as_ref());
        record_probe("Cloud ASR API", &cloud.base_url, result, report);
    } else {
        report.ok("Cloud ASR API", "not used by the current engine");
    }
    let polish = &config.polish;
    if polish.enabled {
        let result = probe(&polish.base_url, &secrets::POLISH, polish.api_key.as_ref());
        record_probe("Polish API", &polish.base_url, result, report);
    } else {
        report.ok("Polish API", "polish is disabled");
    }
}

fn probe(base_url: &str, spec: &SecretSpec, configured: Option<&Secret>) -> Result<()> {
    let key = secrets::resolve(spec, configured).map(|(key, _)| key);
    let api = Api::new(base_url, key, Duration::from_secs(10))?;
    http::send(api.get("/models"))
        .context("GET /models")
        .map(drop)
}

fn record_probe(name: &str, url: &str, result: Result<()>, report: &mut Report) {
    match result {
        Ok(()) => report.ok(name, format!("{url} answers and accepts the key")),
        Err(e) => report.fail(name, format!("{url}: {e:#}")),
    }
}

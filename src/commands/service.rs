use super::{permissions, sign, status};
use crate::cli::{AutostartAction, ServiceCommand};
use crate::config::{Config, EngineKind};
use crate::ipc;
use crate::secrets::{self, Source};
use crate::service::{self, Definition, LABEL, Service};
use crate::theme::Theme;
use anyhow::{Context, Result, bail};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn run(command: ServiceCommand) -> Result<()> {
    let service = Service::current();
    match command {
        ServiceCommand::Install {
            bin,
            no_start,
            no_autostart,
            sign,
            no_sign,
        } => {
            let bin = match bin {
                Some(bin) => std::path::absolute(bin)?,
                None => std::env::current_exe().context("finding this executable")?,
            };
            require_executable(&bin)?;
            if !no_sign {
                sign::before_install(&bin, sign)?;
            }
            install(&service, bin, !no_start, !no_autostart)
        }
        ServiceCommand::Uninstall => {
            if service.uninstall()? {
                eprintln!("removed {LABEL}");
            } else {
                eprintln!("the service is not installed");
            }
            Ok(())
        }
        ServiceCommand::Start => {
            warn_about_foreground(&service)?;
            service.start()?;
            eprintln!("started; `rwave service status` shows whether it stays up");
            Ok(())
        }
        ServiceCommand::Stop => {
            if service.stop()? {
                let next = match service.autostart()? {
                    Some(true) => "at the next login",
                    _ => "with `rwave service start`",
                };
                eprintln!("stopped; it starts again {next}");
            } else {
                eprintln!("the service is not loaded");
            }
            Ok(())
        }
        ServiceCommand::Restart => {
            warn_about_foreground(&service)?;
            service.restart()?;
            eprintln!("restarted");
            Ok(())
        }
        ServiceCommand::Autostart { action } => autostart(&service, action),
        ServiceCommand::Status => {
            status::run(false)?;
            let theme = Theme::stdout();
            print_autostart(&service, theme)?;
            println!(
                "{}     {}",
                theme.secondary("plist:"),
                theme.muted(service.plist().display())
            );
            Ok(())
        }
        ServiceCommand::Logs { lines, follow } => logs(lines, follow),
    }
}

fn autostart(service: &Service, action: AutostartAction) -> Result<()> {
    let on = match action {
        AutostartAction::On => true,
        AutostartAction::Off => false,
        AutostartAction::Status => return print_autostart(service, Theme::stdout()),
    };
    let state = if on { "on" } else { "off" };
    if service.set_autostart(on)? {
        eprintln!("autostart is now {state}");
    } else {
        eprintln!("autostart is already {state}");
    }
    Ok(())
}

fn print_autostart(service: &Service, theme: Theme) -> Result<()> {
    let label = theme.secondary("autostart:");
    match service.autostart()? {
        Some(true) => println!("{label} {}", theme.focus("on")),
        Some(false) => println!("{label} {}", theme.muted("off")),
        None => println!("{label} {}", theme.muted("off (not installed)")),
    }
    Ok(())
}

pub fn install(service: &Service, bin: PathBuf, start: bool, autostart: bool) -> Result<()> {
    let mut definition = Definition::new(bin);
    definition.run_at_load = autostart;
    service.write(&definition)?;
    eprintln!("wrote {}", service.plist().display());
    eprintln!(
        "autostart: {}",
        if autostart {
            "on, it starts at every login"
        } else {
            "off, it starts with `rwave service start`"
        }
    );
    // A broken config file is reported by the service itself.
    for (key, env) in Config::load().map_or_else(|_| Vec::new(), |c| keys_from_env(&c)) {
        eprintln!(
            "{env} does not reach the service; store the key with `rwave config set --keychain {key}`"
        );
    }
    if !start {
        let next = if autostart { ", or the next login" } else { "" };
        eprintln!(
            "not started; it asks for its permissions at the first start: `rwave permissions --for-service`{next}"
        );
        return Ok(());
    }
    warn_about_foreground(service)?;
    eprintln!("starting {LABEL}");
    permissions::start_and_guide(service)
}

/// The APIs in use whose key comes from a variable of this shell: config key and variable name.
fn keys_from_env(config: &Config) -> Vec<(&'static str, &'static str)> {
    let cloud = config.asr.engine == EngineKind::Cloud;
    [
        (cloud, &secrets::CLOUD_ASR),
        (
            config.polish.enabled || config.translate.enabled,
            &secrets::POLISH,
        ),
    ]
    .into_iter()
    .filter(|(in_use, _)| *in_use)
    .filter_map(|(_, spec)| match secrets::resolve(spec, config)? {
        (_, Source::Env(name)) => Some((spec.key, name)),
        _ => None,
    })
    .collect()
}

fn require_executable(bin: &Path) -> Result<()> {
    let metadata = std::fs::metadata(bin).with_context(|| format!("reading {}", bin.display()))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        bail!("{} is not an executable file", bin.display());
    }
    Ok(())
}

/// Only one instance can run; launchd would retry the service until the other one exits.
fn warn_about_foreground(service: &Service) -> Result<()> {
    if service.status()?.job.is_none()
        && let Ok(Some(reply)) = ipc::request(&ipc::socket_path(), ipc::Command::Status)
    {
        eprintln!(
            "note: `rwave listen` is already running (pid {}); the service takes over once you quit it",
            reply.pid.unwrap_or_default()
        );
    }
    Ok(())
}

fn logs(lines: u32, follow: bool) -> Result<()> {
    let mut files = service::log_files().to_vec();
    if !follow {
        files.retain(|f| f.is_file());
    }
    if files.is_empty() {
        eprintln!("no service logs yet");
        return Ok(());
    }
    let mut tail = Command::new("/usr/bin/tail");
    tail.args(["-n", &lines.to_string()]);
    if follow {
        // Waits for files that do not exist yet.
        tail.arg("-F");
    }
    let status = tail.args(files).status().context("running tail")?;
    if !status.success() {
        bail!("tail failed: {status}");
    }
    Ok(())
}

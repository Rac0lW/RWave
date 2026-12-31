use super::{permissions, sign, status};
use crate::cli::ServiceCommand;
use crate::ipc;
use crate::secrets;
use crate::service::{self, Definition, LABEL, Service};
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
            install(&service, bin, no_start)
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
            eprintln!("started; `rwasr service status` shows whether it stays up");
            Ok(())
        }
        ServiceCommand::Stop => {
            if service.stop()? {
                eprintln!("stopped; it starts again at the next login");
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
        ServiceCommand::Status => {
            status::run(false)?;
            println!("plist:    {}", service.plist().display());
            Ok(())
        }
        ServiceCommand::Logs { lines, follow } => logs(lines, follow),
    }
}

fn install(service: &Service, bin: PathBuf, no_start: bool) -> Result<()> {
    service.write(&Definition::new(bin))?;
    eprintln!("wrote {}", service.plist().display());
    let keys = [&secrets::CLOUD_ASR, &secrets::POLISH];
    let from_env = keys
        .iter()
        .flat_map(|spec| [spec.env, spec.fallback_env])
        .any(|name| std::env::var_os(name).is_some());
    if from_env {
        eprintln!(
            "API keys in environment variables do not reach the service; store them with `rwasr config set --keychain`.\n"
        );
    }
    if no_start {
        eprintln!(
            "not started; it asks for its permissions at the first start: `rwasr permissions --for-service`, or the next login"
        );
        return Ok(());
    }
    warn_about_foreground(service)?;
    eprintln!("starting {LABEL}");
    permissions::start_and_guide(service)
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
            "note: `rwasr listen` is already running (pid {}); the service takes over once you quit it",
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

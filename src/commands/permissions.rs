use super::confirm;
use crate::cli::PermissionsArgs;
use crate::config::Config;
use crate::platform::macos::permissions::{self, Permission};
use crate::prompts::{Holder, Report, ReportFile};
use crate::service::Service;
use crate::theme::Theme;
use anyhow::{Context, Result};
use std::io::IsTerminal;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long to wait for someone to answer the microphone dialog.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);
/// The service reports its permissions right after it starts, before it loads a model.
const REPORT_TIMEOUT: Duration = Duration::from_secs(10);

pub fn run(args: PermissionsArgs) -> Result<()> {
    let config = Config::load()?;
    if !args.for_service && args.bin.is_none() {
        return for_terminal(&config, args.open);
    }
    let service = Service::current();
    if args.bin.is_none() && service.status()?.installed {
        eprintln!("restarting the service, so that it asks for what it lacks");
        return start_and_guide(&service);
    }
    let bin = match args.bin {
        Some(bin) => bin,
        None => std::env::current_exe().context("finding this executable")?,
    };
    let bin = bin
        .canonicalize()
        .with_context(|| format!("finding {}", bin.display()))?;
    let needed: Vec<_> = Permission::ALL
        .into_iter()
        .filter(|p| args.open || p.needed(&config))
        .collect();
    guide(&needed, Some(&bin))
}

/// Asks in the name of the terminal app, which macOS holds responsible for what runs in it.
pub fn for_terminal(config: &Config, open_all: bool) -> Result<()> {
    let missing = permissions::missing(config);
    if missing.contains(&Permission::InputMonitoring) {
        permissions::request_input_monitoring_prompt();
    }
    if missing.contains(&Permission::Accessibility) {
        permissions::request_accessibility_prompt();
    }
    if missing.contains(&Permission::Microphone) {
        let _ = permissions::request_microphone_prompt().recv_timeout(ANSWER_TIMEOUT);
    }
    let missing = permissions::missing(config);
    for permission in Permission::ALL {
        let state = if permission.granted() {
            "allowed"
        } else if missing.contains(&permission) {
            "missing"
        } else {
            "missing, but not needed for this output mode"
        };
        println!("{:<17} {state}", permission.name());
    }
    if open_all {
        guide(&Permission::ALL, None)
    } else if missing.is_empty() {
        Ok(())
    } else {
        guide(&missing, None)?;
        eprintln!("\nmacOS may want the terminal app restarted before a change applies");
        Ok(())
    }
}

/// Starts the installed service anew and helps with the permissions it reports as missing.
pub fn start_and_guide(service: &Service) -> Result<()> {
    let file = ReportFile::of(Holder::Service);
    file.forget()?;
    service.restart()?;
    let Some(report) = wait_for_report(&file, None) else {
        eprintln!(
            "the service has not reported its permissions; see `rwasr service status` and `rwasr service logs`"
        );
        return Ok(());
    };
    if report.missing.is_empty() {
        eprintln!("the service has all permissions");
        return Ok(());
    }
    guide(&report.missing, Some(&report.build.path))?;
    if !std::io::stdin().is_terminal() {
        eprintln!("\nthen run `rwasr service restart`");
        return Ok(());
    }
    if !confirm("Restart the service to apply the changes?", true)? {
        return Ok(());
    }
    service.restart()?;
    match wait_for_report(&file, Some(report.pid)) {
        Some(report) if report.missing.is_empty() => eprintln!("the service has all permissions"),
        Some(report) => {
            let names: Vec<_> = report.missing.iter().map(|p| p.name()).collect();
            eprintln!(
                "still missing: {}. `rwasr permissions --for-service` starts over",
                names.join(", ")
            );
        }
        None => eprintln!("restarted; `rwasr service status` shows whether it stays up"),
    }
    Ok(())
}

/// Waits for a report by another process than `old`.
fn wait_for_report(file: &ReportFile, old: Option<u32>) -> Option<Report> {
    let deadline = Instant::now() + REPORT_TIMEOUT;
    loop {
        match file.read() {
            Some(report) if Some(report.pid) != old => return Some(report),
            _ if Instant::now() > deadline => return None,
            _ => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Opens the System Settings panes one after the other, since they share one window. `service` is
/// the program to allow; without it that is the terminal app.
fn guide(wanted: &[Permission], service: Option<&Path>) -> Result<()> {
    match service {
        Some(bin) => {
            eprintln!(
                "\nmacOS gives the service its own permissions. Allow\n  {}\nIf a list lacks it, drag it there from the Finder window.",
                Theme::stderr().primary(bin.display())
            );
            warn_on_error(permissions::reveal_in_finder(bin));
        }
        None => eprintln!("\nAllow your terminal app in System Settings:"),
    }
    let theme = Theme::stderr();
    let pane = |p: &Permission| format!("Privacy & Security > {}", p.name());
    for (i, permission) in wanted.iter().enumerate() {
        let purpose = format!("for {}", permission.purpose());
        eprintln!("{}", theme.step_item(i, &pane(permission), &purpose));
    }
    if !std::io::stdin().is_terminal() {
        if let Some(first) = wanted.first() {
            warn_on_error(first.open_settings());
        }
        return Ok(());
    }
    let total = wanted.len();
    for (i, permission) in wanted.iter().enumerate() {
        let current = i + 1;
        if i > 0 {
            eprint!(
                "{} {} ",
                theme.primary(format!("Press Enter for step {current}/{total}")),
                theme.muted('›')
            );
            std::io::stdin().read_line(&mut String::new())?;
        }
        let header = theme.step_header(current, total, &pane(permission), "opening now");
        eprintln!("\n{header}");
        warn_on_error(permission.open_settings());
    }
    Ok(())
}

/// The instructions are on the screen anyway.
fn warn_on_error(opened: Result<()>) {
    if let Err(e) = opened {
        tracing::warn!("{e:#}");
    }
}

//! The per-user LaunchAgent that keeps `rwasr listen` running.
use crate::paths;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

pub const LABEL: &str = "io.rwasr.agent";
/// launchd kills a job that ignores SIGTERM after 5 seconds.
const UNLOAD_TIMEOUT: Duration = Duration::from_secs(10);

pub fn log_files() -> [PathBuf; 2] {
    ["service.out.log", "service.err.log"].map(|name| paths::state_dir().join(name))
}

/// What the LaunchAgent runs, and with which environment.
pub struct Definition {
    pub program: PathBuf,
    pub environment: BTreeMap<String, String>,
    pub stdout: PathBuf,
    pub stderr: PathBuf,
    /// Whether launchd starts the job as soon as it is loaded, which is at every login.
    pub run_at_load: bool,
}

impl Definition {
    pub fn new(program: PathBuf) -> Self {
        let [stdout, stderr] = log_files();
        Self {
            program,
            environment: environment(std::env::vars_os()),
            stdout,
            stderr,
            run_at_load: true,
        }
    }

    pub fn to_plist(&self) -> Result<String> {
        let program = xml_path(&self.program)?;
        let stdout = xml_path(&self.stdout)?;
        let stderr = xml_path(&self.stderr)?;
        let run_at_load = self.run_at_load;
        let wait_for_start = !run_at_load;
        let mut environment = String::new();
        for (name, value) in &self.environment {
            environment += &format!(
                "\t\t<key>{}</key>\n\t\t<string>{}</string>\n",
                xml(name)?,
                xml(value).with_context(|| format!("environment variable {name}"))?
            );
        }
        Ok(format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{LABEL}</string>
	<key>ProgramArguments</key>
	<array>
		<string>{program}</string>
		<string>listen</string>
	</array>
	<key>RunAtLoad</key>
	<{run_at_load}/>
	<key>KeepAlive</key>
	<dict>
		<key>AfterInitialDemand</key>
		<{wait_for_start}/>
		<key>SuccessfulExit</key>
		<false/>
	</dict>
	<key>StandardOutPath</key>
	<string>{stdout}</string>
	<key>StandardErrorPath</key>
	<string>{stderr}</string>
	<key>EnvironmentVariables</key>
	<dict>
{environment}	</dict>
</dict>
</plist>
"#
        ))
    }
}

/// `SuccessfulExit` alone makes launchd start the job at login whatever `RunAtLoad` says, unless
/// `AfterInitialDemand` holds it back. So these two keys always change together.
fn autostart_edits(on: bool) -> [(&'static str, bool); 2] {
    [("RunAtLoad", on), ("KeepAlive.AfterInitialDemand", !on)]
}

/// Runs macOS's own property list tool, which also understands hand-edited and binary files.
fn plutil(args: &[&str], plist: &[u8]) -> Result<Vec<u8>> {
    let mut child = Command::new("/usr/bin/plutil")
        .args(args)
        .args(["-o", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running plutil")?;
    let mut stdin = child.stdin.take().context("plutil has no input")?;
    let written = stdin.write_all(plist);
    drop(stdin);
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!("plutil {}: {}", args.join(" "), message(&out));
    }
    written?;
    Ok(out.stdout)
}

/// launchd starts jobs with a bare environment, so the variables that locate files and downloads
/// are copied. API keys are not: the plist is a plain file.
fn environment(vars: impl Iterator<Item = (OsString, OsString)>) -> BTreeMap<String, String> {
    vars.filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, value)| {
            !value.is_empty()
                && (matches!(&**name, "PATH" | "HOME" | "HF_ENDPOINT") || name.starts_with("XDG_"))
        })
        .collect()
}

fn xml_path(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    xml(text)
}

fn xml(text: &str) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {
                bail!("{text:?} contains a character that a property list cannot hold")
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

/// What launchd says about the loaded job.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Job {
    pub state: Option<String>,
    pub pid: Option<u32>,
    pub last_exit: Option<String>,
}

impl Job {
    /// `launchctl print` is meant for people, so anything missing is simply left out.
    fn parse(printed: &str) -> Self {
        let field = |name: &str| {
            printed.lines().find_map(|line| {
                let value = line.trim().strip_prefix(name)?.strip_prefix(" = ")?;
                Some(value.to_owned())
            })
        };
        Self {
            state: field("state"),
            pid: field("pid").and_then(|pid| pid.parse().ok()),
            last_exit: field("last exit code"),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub installed: bool,
    pub plist: PathBuf,
    /// Whether the service starts at login. `None` without a readable plist.
    pub autostart: Option<bool>,
    /// `None` if launchd does not have the job loaded.
    pub job: Option<Job>,
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match (self.installed, &self.job) {
            (true, Some(_)) => "installed, loaded",
            (true, None) => "installed, not loaded",
            (false, Some(_)) => "loaded, but its plist is gone",
            (false, None) => "not installed",
        })?;
        let Some(job) = &self.job else { return Ok(()) };
        if let Some(state) = &job.state {
            write!(f, ", {state}")?;
        }
        if let Some(pid) = job.pid {
            write!(f, " (pid {pid})")?;
        } else if let Some(code) = &job.last_exit {
            write!(f, " (last exit code {code})")?;
        }
        Ok(())
    }
}

pub struct Service {
    launchctl: PathBuf,
    /// `gui/<uid>`
    domain: String,
    plist: PathBuf,
}

/// Whether launchd started this process as the service.
pub fn is_this_process() -> bool {
    std::env::var_os("XPC_SERVICE_NAME").is_some_and(|name| name == LABEL)
}

impl Service {
    pub fn current() -> Self {
        // SAFETY: takes no arguments and cannot fail.
        let uid = unsafe { libc::getuid() };
        Self {
            launchctl: "launchctl".into(),
            domain: format!("gui/{uid}"),
            plist: paths::launch_agents_dir().join(format!("{LABEL}.plist")),
        }
    }

    pub fn plist(&self) -> &Path {
        &self.plist
    }

    pub fn status(&self) -> Result<Status> {
        Ok(Status {
            installed: self.plist.is_file(),
            plist: self.plist.clone(),
            autostart: self.autostart().unwrap_or_else(|e| {
                tracing::warn!("{e:#}");
                None
            }),
            job: self.job()?,
        })
    }

    /// Reads `RunAtLoad` from the installed plist. `Ok(None)` means there is no plist.
    pub fn autostart(&self) -> Result<Option<bool>> {
        if !self.plist.is_file() {
            return Ok(None);
        }
        let read = || -> Result<bool> {
            let json = plutil(&["-convert", "json"], &std::fs::read(&self.plist)?)?;
            let plist: serde_json::Value = serde_json::from_slice(&json)?;
            Ok(plist["RunAtLoad"].as_bool().unwrap_or(false))
        };
        read()
            .map(Some)
            .with_context(|| format!("reading {}", self.plist.display()))
    }

    /// Changes only the login behavior of the installed plist. A loaded job is reloaded, and it
    /// keeps running. Returns whether anything changed.
    pub fn set_autostart(&self, on: bool) -> Result<bool> {
        self.require_installed()?;
        if self.autostart()? == Some(on) {
            return Ok(false);
        }
        let mut plist = std::fs::read(&self.plist)?;
        for (key, value) in autostart_edits(on) {
            plist = plutil(&["-replace", key, "-bool", &value.to_string()], &plist)
                .with_context(|| format!("editing {}", self.plist.display()))?;
        }
        paths::write_atomic(&self.plist, &plist)?;
        if self.job()?.is_some() {
            self.restart()?;
        }
        Ok(true)
    }

    pub fn write(&self, definition: &Definition) -> Result<()> {
        // launchd does not create the directory of the log files.
        for log in [&definition.stdout, &definition.stderr] {
            let dir = log.parent().context("log path has no directory")?;
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        paths::write_atomic(&self.plist, definition.to_plist()?.as_bytes())
    }

    /// Returns whether there was anything to remove.
    pub fn uninstall(&self) -> Result<bool> {
        let was_loaded = self.stop()?;
        match std::fs::remove_file(&self.plist) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(was_loaded),
            Err(e) => Err(e).with_context(|| format!("removing {}", self.plist.display())),
        }
    }

    /// Runs the job if it is not running yet.
    pub fn start(&self) -> Result<()> {
        self.require_installed()?;
        if self.job()?.is_some() {
            return self.checked(&["kickstart", &self.target()]);
        }
        self.load_and_run()
    }

    /// Loads the plist anew, so changes to it apply. The old process gets to exit cleanly.
    pub fn restart(&self) -> Result<()> {
        self.require_installed()?;
        self.stop()?;
        self.load_and_run()
    }

    /// Unloads the job and waits until it is gone. Returns whether it was loaded.
    pub fn stop(&self) -> Result<bool> {
        if self.job()?.is_none() {
            return Ok(false);
        }
        let out = self.launchctl(&["bootout", &self.target()])?;
        let deadline = Instant::now() + UNLOAD_TIMEOUT;
        while self.job()?.is_some() {
            if !out.status.success() || Instant::now() > deadline {
                bail!("launchctl could not stop {LABEL}: {}", message(&out));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(true)
    }

    fn require_installed(&self) -> Result<()> {
        if !self.plist.is_file() {
            bail!("the service is not installed; run `rwasr service install`");
        }
        Ok(())
    }

    fn load_and_run(&self) -> Result<()> {
        let plist = self.plist.to_str().context("plist path is not UTF-8")?;
        self.checked(&["bootstrap", &self.domain, plist])?;
        if self.autostart()? == Some(true) {
            return Ok(());
        }
        // Loading alone does not run it.
        self.checked(&["kickstart", &self.target()])
    }

    fn target(&self) -> String {
        format!("{}/{LABEL}", self.domain)
    }

    fn job(&self) -> Result<Option<Job>> {
        let out = self.launchctl(&["print", &self.target()])?;
        let loaded = out.status.success();
        Ok(loaded.then(|| Job::parse(&String::from_utf8_lossy(&out.stdout))))
    }

    fn checked(&self, args: &[&str]) -> Result<()> {
        let out = self.launchctl(args)?;
        if !out.status.success() {
            bail!("`launchctl {}` failed: {}", args.join(" "), message(&out));
        }
        Ok(())
    }

    fn launchctl(&self, args: &[&str]) -> Result<Output> {
        Command::new(&self.launchctl)
            .args(args)
            .output()
            .context("running launchctl")
    }
}

fn message(out: &Output) -> String {
    let text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if text.is_empty() {
        out.status.to_string()
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn definition(dir: &Path) -> Definition {
        Definition {
            program: "/opt/R&D <\"tools\">/it's/rwasr".into(),
            environment: BTreeMap::from([
                ("HOME".into(), "/Users/a&b".into()),
                ("PATH".into(), "/usr/bin:/bin".into()),
            ]),
            stdout: dir.join("state/service.out.log"),
            stderr: dir.join("state/service.err.log"),
            run_at_load: true,
        }
    }

    /// A stand-in for launchctl that logs its arguments and remembers whether the job is loaded.
    fn fake(dir: &Path) -> Service {
        let launchctl = dir.join("launchctl");
        let script = r#"#!/bin/sh
cd "$(dirname "$0")" || exit 1
echo "$@" >> calls
case "$1" in
print) [ -f loaded ] || { echo "Could not find service" >&2; exit 113; }
       printf 'x = {\n\tstate = running\n\tpid = 42\n\tlast exit code = (never exited)\n}\n' ;;
bootstrap) [ ! -f loaded ] || { echo "Bootstrap failed: 5" >&2; exit 5; }; touch loaded ;;
bootout) [ ! -f stuck ] || { echo "nope" >&2; exit 1; }; rm loaded ;;
esac
"#;
        std::fs::write(&launchctl, script).unwrap();
        std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        Service {
            launchctl,
            domain: "gui/1".into(),
            plist: dir.join("LaunchAgents/io.rwasr.agent.plist"),
        }
    }

    /// Changes made through the fake since the last call.
    fn calls(dir: &Path) -> Vec<String> {
        let log = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
        let _ = std::fs::remove_file(dir.join("calls"));
        log.lines()
            .filter(|l| !l.starts_with("print"))
            .map(Into::into)
            .collect()
    }

    /// Reads one value back with Apple's own parser.
    fn extract(plist: &Path, key: &str) -> String {
        let out = Command::new("/usr/bin/plutil")
            .args(["-extract", key, "raw", "-o", "-"])
            .arg(plist)
            .output()
            .unwrap();
        assert!(out.status.success(), "{key}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }

    #[test]
    fn plist_is_read_back_by_macos_as_written() {
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        service.write(&definition(dir.path())).unwrap();
        assert!(dir.path().join("state").is_dir());
        let state = dir.path().join("state").display().to_string();
        for (key, value) in [
            ("Label", LABEL),
            ("ProgramArguments", "2"),
            ("ProgramArguments.0", "/opt/R&D <\"tools\">/it's/rwasr"),
            ("ProgramArguments.1", "listen"),
            ("RunAtLoad", "true"),
            ("KeepAlive.SuccessfulExit", "false"),
            ("KeepAlive.AfterInitialDemand", "false"),
            ("StandardOutPath", &format!("{state}/service.out.log")),
            ("StandardErrorPath", &format!("{state}/service.err.log")),
            ("EnvironmentVariables.HOME", "/Users/a&b"),
            ("EnvironmentVariables.PATH", "/usr/bin:/bin"),
        ] {
            assert_eq!(extract(service.plist(), key), value, "{key}");
        }
    }

    #[test]
    fn a_new_plist_starts_at_login_only_if_wanted() {
        assert!(Definition::new("/bin/rwasr".into()).run_at_load);
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        assert_eq!(service.autostart().unwrap(), None);
        for on in [true, false] {
            let mut definition = definition(dir.path());
            definition.run_at_load = on;
            service.write(&definition).unwrap();
            for (key, value) in autostart_edits(on) {
                assert_eq!(extract(service.plist(), key), value.to_string(), "{key}");
            }
            assert_eq!(service.autostart().unwrap(), Some(on));
            assert_eq!(service.status().unwrap().autostart, Some(on));
        }
    }

    #[test]
    fn autostart_changes_nothing_else_and_keeps_the_job_running() {
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        assert!(service.set_autostart(false).is_err());
        let mut definition = definition(dir.path());
        service.write(&definition).unwrap();
        let edit = Command::new("/usr/bin/plutil")
            .args(["-insert", "Nice", "-integer", "5"])
            .arg(service.plist())
            .status()
            .unwrap();
        assert!(edit.success());

        assert!(service.set_autostart(false).unwrap());
        assert!(!service.set_autostart(false).unwrap());
        assert_eq!(calls(dir.path()), [""; 0], "it was not loaded");
        assert_eq!(service.autostart().unwrap(), Some(false));
        assert_eq!(extract(service.plist(), "Nice"), "5");
        for (key, value) in [
            ("ProgramArguments.0", "/opt/R&D <\"tools\">/it's/rwasr"),
            ("EnvironmentVariables.HOME", "/Users/a&b"),
            ("KeepAlive.SuccessfulExit", "false"),
        ] {
            assert_eq!(extract(service.plist(), key), value, "{key}");
        }

        let bootstrap = format!("bootstrap gui/1 {}", service.plist().display());
        let (bootout, kickstart) = (
            "bootout gui/1/io.rwasr.agent",
            "kickstart gui/1/io.rwasr.agent",
        );
        service.start().unwrap();
        assert_eq!(calls(dir.path()), [&*bootstrap, kickstart]);
        assert!(service.set_autostart(true).unwrap());
        assert_eq!(calls(dir.path()), [bootout, &*bootstrap]);
        assert!(service.set_autostart(false).unwrap());
        assert_eq!(calls(dir.path()), [bootout, &*bootstrap, kickstart]);

        definition.run_at_load = true;
        service.write(&definition).unwrap();
        assert_eq!(service.autostart().unwrap(), Some(true));
    }

    #[test]
    fn plists_from_before_autostart_can_be_switched() {
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        let old = definition(dir.path())
            .to_plist()
            .unwrap()
            .replace("\t\t<key>AfterInitialDemand</key>\n\t\t<false/>\n", "");
        assert!(!old.contains("AfterInitialDemand"));
        paths::write_atomic(service.plist(), old.as_bytes()).unwrap();
        assert_eq!(service.autostart().unwrap(), Some(true));
        assert!(service.set_autostart(false).unwrap());
        assert_eq!(
            extract(service.plist(), "KeepAlive.AfterInitialDemand"),
            "true"
        );

        std::fs::write(service.plist(), "garbage").unwrap();
        assert!(service.set_autostart(true).is_err());
        assert_eq!(service.status().unwrap().autostart, None);
    }

    #[test]
    fn xml_is_escaped_and_control_characters_are_refused() {
        assert_eq!(
            xml(r#"<a b="c">&amp; it's 中文"#).unwrap(),
            "&lt;a b=&quot;c&quot;&gt;&amp;amp; it&apos;s 中文"
        );
        for bad in ["a\0b", "a\nb", "\u{1b}[0m"] {
            assert!(xml(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_harmless_variables_are_copied() {
        let vars = [
            ("PATH", "/bin"),
            ("HOME", "/Users/a"),
            ("XDG_STATE_HOME", "/s"),
            ("XDG_DATA_HOME", ""),
            ("HF_ENDPOINT", "https://hf.example"),
            ("OPENAI_API_KEY", "sk-secret"),
            ("RWASR_ASR_API_KEY", "sk-secret"),
        ];
        let kept = environment(vars.into_iter().map(|(k, v)| (k.into(), v.into())));
        let names: Vec<_> = kept.keys().map(String::as_str).collect();
        assert_eq!(names, ["HF_ENDPOINT", "HOME", "PATH", "XDG_STATE_HOME"]);
    }

    #[test]
    fn lifecycle_converges() {
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        let plist = service.plist().display().to_string();
        let bootstrap = format!("bootstrap gui/1 {plist}");
        assert!(service.start().is_err());
        assert!(service.restart().is_err());
        assert!(!service.stop().unwrap());
        assert!(!service.uninstall().unwrap());
        assert_eq!(calls(dir.path()), [""; 0]);

        service.write(&definition(dir.path())).unwrap();
        assert!(service.status().unwrap().job.is_none());
        service.start().unwrap();
        assert_eq!(calls(dir.path()), [&*bootstrap]);
        assert_eq!(service.status().unwrap().job.unwrap().pid, Some(42));
        service.start().unwrap();
        assert_eq!(calls(dir.path()), ["kickstart gui/1/io.rwasr.agent"]);
        service.restart().unwrap();
        assert_eq!(
            calls(dir.path()),
            ["bootout gui/1/io.rwasr.agent", &bootstrap]
        );
        assert!(service.uninstall().unwrap());
        assert_eq!(calls(dir.path()), ["bootout gui/1/io.rwasr.agent"]);
        assert!(!service.status().unwrap().installed);
    }

    #[test]
    fn a_job_that_cannot_be_stopped_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let service = fake(dir.path());
        service.write(&definition(dir.path())).unwrap();
        service.start().unwrap();
        std::fs::write(dir.path().join("stuck"), "").unwrap();
        let e = service.uninstall().unwrap_err().to_string();
        assert!(e.contains("nope"), "{e}");
        assert!(service.plist().exists());
    }

    #[test]
    fn job_status_is_parsed() {
        let printed = "gui/501/io.rwasr.agent = {\n\tactive count = 0\n\tstate = spawn scheduled\n\tlast exit code = 1\n\tsub = {\n\t\tstate = other\n\t}\n}\n";
        let job = Job::parse(printed);
        assert_eq!(job.state.as_deref(), Some("spawn scheduled"));
        assert_eq!((job.pid, job.last_exit.as_deref()), (None, Some("1")));
        assert_eq!(Job::parse("format changed"), Job::default());
    }
}

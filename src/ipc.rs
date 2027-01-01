//! Control socket of a running `rwasr listen`: one JSON object per line in each direction.
use crate::paths;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Longer than the daemon takes to give up on its own event loop.
const TIMEOUT: Duration = Duration::from_secs(8);
const MAX_LINE: u64 = 4096;

pub fn socket_path() -> PathBuf {
    paths::state_dir().join("rwasr.sock")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Status,
    Toggle,
    Start,
    Stop,
    Cancel,
    /// Switches translation of the current recording.
    Translate,
}

#[derive(Serialize, Deserialize)]
struct Request {
    command: Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DaemonState {
    Idle,
    Recording,
    Transcribing,
}

impl DaemonState {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording => "recording",
            Self::Transcribing => "transcribing",
        }
    }
}

/// `state` is the state after the command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<DaemonState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// `Some(true)` while recording with translation switched on, else absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translating: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Reply {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            state: None,
            engine: None,
            pid: None,
            translating: None,
            error: Some(message.into()),
        }
    }
}

impl std::fmt::Display for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.state.map_or("running", DaemonState::name))?;
        if self.translating == Some(true) {
            f.write_str(" [translate]")?;
        }
        if let (Some(engine), Some(pid)) = (&self.engine, self.pid) {
            write!(f, " ({engine}, pid {pid})")?;
        }
        match &self.error {
            Some(error) => write!(f, ": {error}"),
            None => Ok(()),
        }
    }
}

/// Removes the socket file when dropped. The accepting thread lives as long as the process.
pub struct Socket(PathBuf);

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Answers clients on a thread of its own. The caller must hold the single-instance lock: a socket
/// file that already exists is taken for the leftover of a crash and replaced.
pub fn serve(
    path: &Path,
    handle: impl Fn(Command) -> Reply + Send + Sync + 'static,
) -> Result<Socket> {
    let context = || format!("creating the control socket {}", path.display());
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket()) {
        std::fs::remove_file(path).with_context(context)?;
    }
    let listener = UnixListener::bind(path).with_context(context)?;
    let socket = Socket(path.to_owned());
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).with_context(context)?;
    let handle = Arc::new(handle);
    std::thread::Builder::new()
        .name("ipc".into())
        .spawn(move || {
            for client in listener.incoming() {
                let handle = handle.clone();
                let served = client.and_then(|client| {
                    // A thread each, so that a stalled client cannot block the others.
                    std::thread::Builder::new()
                        .name("ipc-client".into())
                        .spawn(move || converse(&client, &*handle))
                });
                if let Err(e) = served {
                    tracing::debug!("control socket: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })?;
    Ok(socket)
}

/// Answers every line until the client hangs up, stalls or sends too much.
fn converse(client: &UnixStream, handle: &dyn Fn(Command) -> Reply) -> std::io::Result<()> {
    client.set_read_timeout(Some(TIMEOUT))?;
    client.set_write_timeout(Some(TIMEOUT))?;
    let mut lines = BufReader::new(client);
    loop {
        let mut line = Vec::new();
        if lines.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        let too_long = line.len() as u64 == MAX_LINE && !line.ends_with(b"\n");
        let reply = match serde_json::from_slice::<Request>(&line) {
            _ if too_long => Reply::error("request too long"),
            Ok(request) => handle(request.command),
            Err(e) => Reply::error(format!("bad request: {e}")),
        };
        send_line(client, &reply)?;
        if too_long {
            return Ok(());
        }
    }
}

fn send_line(mut stream: &UnixStream, message: &impl Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    stream.write_all(&line)
}

/// Sends one command. `Ok(None)` means that nothing is listening.
pub fn request(path: &Path, command: Command) -> Result<Option<Reply>> {
    let stream = match UnixStream::connect(path) {
        Ok(stream) => stream,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {
            return Ok(None);
        }
        Err(e) => return Err(e).with_context(|| format!("connecting to {}", path.display())),
    };
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    send_line(&stream, &Request { command }).context("asking the running rwasr")?;
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .context("the running rwasr did not answer")?;
    if line.is_empty() {
        bail!("the running rwasr hung up without an answer");
    }
    let reply = serde_json::from_str(&line)
        .with_context(|| format!("unexpected answer from the running rwasr: {}", line.trim()))?;
    Ok(Some(reply))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HotkeyConfig;
    use crate::hotkey::{Action, External, Input, Machine};
    use std::sync::Mutex;
    use std::time::Instant;

    /// Serves a real gesture machine, as `listen` does, without a microphone.
    fn daemon(path: &Path) -> (Socket, Arc<Mutex<Machine>>) {
        let machine = Arc::new(Mutex::new(Machine::new(&HotkeyConfig::default())));
        let served = machine.clone();
        let socket = serve(path, move |command| {
            let mut machine = served.lock().unwrap();
            match command {
                Command::Status => None,
                Command::Toggle => machine.external(External::Toggle),
                Command::Start => machine.external(External::Start),
                Command::Stop => machine.external(External::Stop),
                Command::Cancel => machine.external(External::Cancel),
                Command::Translate => machine.external(External::Translate),
            };
            Reply {
                ok: true,
                state: Some(if machine.is_recording() {
                    DaemonState::Recording
                } else {
                    DaemonState::Idle
                }),
                engine: Some("tinyasr".into()),
                pid: Some(std::process::id()),
                translating: None,
                error: None,
            }
        })
        .unwrap();
        (socket, machine)
    }

    #[test]
    fn commands_round_trip_and_share_state_with_the_hotkey() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let (_socket, machine) = daemon(&path);
        let send = |command| {
            let reply = request(&path, command).unwrap().unwrap();
            assert!(reply.ok);
            assert_eq!(reply.engine.as_deref(), Some("tinyasr"));
            assert_eq!(reply.pid, Some(std::process::id()));
            reply.state.unwrap()
        };
        use DaemonState::{Idle, Recording};
        for (command, state) in [
            (Command::Status, Idle),
            (Command::Toggle, Recording),
            (Command::Status, Recording),
            (Command::Toggle, Idle),
            (Command::Start, Recording),
            (Command::Start, Recording),
            (Command::Stop, Idle),
            (Command::Stop, Idle),
            (Command::Translate, Idle),
            (Command::Start, Recording),
            (Command::Translate, Recording),
            (Command::Cancel, Idle),
            (Command::Toggle, Recording),
        ] {
            assert_eq!(send(command), state, "{command:?}");
        }
        {
            let mut machine = machine.lock().unwrap();
            machine.input(Input::TargetDown, Instant::now());
            let action = machine.input(Input::TargetUp, Instant::now());
            assert_eq!(action, Some(Action::ToggleStop));
        }
        assert_eq!(send(Command::Status), Idle);
    }

    #[test]
    fn replies_mention_translation_only_while_it_is_on() {
        let old = r#"{"ok":true,"state":"recording","engine":"tinyasr","pid":7}"#;
        let mut reply: Reply = serde_json::from_str(old).unwrap();
        assert_eq!(reply.to_string(), "recording (tinyasr, pid 7)");
        assert_eq!(serde_json::to_string(&reply).unwrap(), old);
        reply.translating = Some(true);
        assert_eq!(reply.to_string(), "recording [translate] (tinyasr, pid 7)");
        let json = serde_json::to_string(&reply).unwrap();
        assert!(json.contains(r#""translating":true"#), "{json}");
    }

    #[test]
    fn stale_sockets_are_replaced_and_clean_exits_leave_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        assert_eq!(request(&path, Command::Status).unwrap(), None);
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        assert_eq!(request(&path, Command::Status).unwrap(), None);

        let (socket, _) = daemon(&path);
        assert!(request(&path, Command::Status).unwrap().is_some());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        drop(socket);
        assert!(!path.exists());
    }

    #[test]
    fn other_files_are_not_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        std::fs::write(&path, "mine").unwrap();
        assert!(serve(&path, |_| Reply::error("")).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
    }

    #[test]
    fn one_connection_carries_many_lines_and_survives_bad_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let _daemon = daemon(&path);
        // Must not hold up the client below.
        let _stalled = UnixStream::connect(&path).unwrap();

        let stream = UnixStream::connect(&path).unwrap();
        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        let mut replies = BufReader::new(&stream);
        let mut ask = |line: &str| {
            (&stream).write_all(line.as_bytes()).unwrap();
            let mut reply = String::new();
            replies.read_line(&mut reply).unwrap();
            serde_json::from_str::<serde_json::Value>(&reply).unwrap()
        };
        assert_eq!(ask("{\"command\":\"start\"}\n")["state"], "recording");
        for bad in ["nonsense\n", "{\"command\":\"explode\"}\n", "\n"] {
            let reply = ask(bad);
            assert_eq!(reply["ok"], false);
            assert!(reply["error"].as_str().unwrap().contains("bad request"));
        }
        assert_eq!(ask("{\"command\":\"status\"}\n")["state"], "recording");
        let reply = ask(&"x".repeat(MAX_LINE as usize));
        assert_eq!(reply["error"], "request too long");
    }
}

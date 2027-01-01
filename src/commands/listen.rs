use super::permissions::ANSWER_TIMEOUT;
use super::{translate, usable_audio};
use crate::audio::capture::RawClip;
use crate::audio::cue::{self, Cue};
use crate::audio::duck::{self, Recovery};
use crate::cli::ListenArgs;
use crate::config::{
    AudioConfig, Config, EngineKind, HotkeyKey, HotkeyMode, OutputConfig, OutputMode,
    TranslateConfig,
};
use crate::history::{HistorySource, Recorder};
use crate::hotkey::{Action, External, Input, Machine};
use crate::ipc::{self, DaemonState, Reply};
use crate::paths;
use crate::pipeline::{self, Pipeline};
use crate::platform::macos::permissions::{self, Permission};
use crate::platform::macos::{app_name, hotkey, paste};
use crate::prompts::{Build, Holder, ReportFile};
use crate::recorder::Recording;
use crate::service;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

enum Event {
    Hotkey(Input, Instant),
    Ipc(ipc::Command, mpsc::Sender<Reply>),
    Quit,
}

/// A finished recording on its way to the transcription thread.
struct Job {
    clip: RawClip,
    target: Option<i64>,
    translate: bool,
}

struct Session {
    audio: AudioConfig,
    engine: EngineKind,
    machine: Machine,
    recording: Option<Recording>,
    translate: TranslateConfig,
    /// Whether a recording starts with translation on: `--translate`.
    always_translate: bool,
    /// Whether the current recording will be translated.
    translate_recording: bool,
    jobs: mpsc::Sender<Job>,
    /// Jobs sent and not finished yet.
    pending: Arc<AtomicUsize>,
}

impl Session {
    fn perform(&mut self, action: Action) -> Result<()> {
        if action == Action::ToggleTranslate {
            if let Some(recording) = self.recording.as_mut() {
                self.translate_recording = !self.translate_recording;
                translate::announce(self.translate_recording, &self.translate);
                recording.play_translate_cue(self.translate_recording);
            }
            return Ok(());
        }
        // The choice belongs to one recording, which starts or ends here.
        let translate = std::mem::replace(&mut self.translate_recording, self.always_translate);
        match action {
            Action::ToggleTranslate => {}
            Action::ToggleStart | Action::HoldStart => match Recording::start(&self.audio) {
                Ok(started) => {
                    self.recording = Some(started);
                    eprintln!("recording…");
                }
                Err(e) => {
                    self.machine.abandon_recording();
                    return Err(e.context("cannot record"));
                }
            },
            Action::ToggleStop | Action::HoldStop => {
                if let Some(recording) = self.recording.take() {
                    let target = paste::frontmost_pid();
                    let clip = recording.stop();
                    self.pending.fetch_add(1, Ordering::SeqCst);
                    self.jobs
                        .send(Job {
                            clip,
                            target,
                            translate,
                        })
                        .context("the transcription thread stopped")?;
                }
            }
            Action::Cancel => {
                if let Some(recording) = self.recording.take() {
                    recording.cancel();
                    eprintln!("cancelled");
                }
            }
        }
        Ok(())
    }

    fn answer(&mut self, command: ipc::Command) -> Reply {
        if command == ipc::Command::Translate && !self.translate.enabled {
            return Reply::error("translation is off; run `rwasr translate setup`");
        }
        let request = match command {
            ipc::Command::Status => None,
            ipc::Command::Toggle => Some(External::Toggle),
            ipc::Command::Start => Some(External::Start),
            ipc::Command::Stop => Some(External::Stop),
            ipc::Command::Cancel => Some(External::Cancel),
            ipc::Command::Translate => Some(External::Translate),
        };
        let done = match request.and_then(|request| self.machine.external(request)) {
            Some(action) => self.perform(action),
            None => Ok(()),
        };
        let error = done.err().map(|e| {
            tracing::error!("{e:#}");
            format!("{e:#}")
        });
        Reply {
            ok: error.is_none(),
            state: Some(self.state()),
            engine: Some(self.engine.name().into()),
            pid: Some(std::process::id()),
            translating: (self.recording.is_some() && self.translate_recording).then_some(true),
            error,
        }
    }

    fn state(&self) -> DaemonState {
        if self.recording.is_some() {
            DaemonState::Recording
        } else if self.pending.load(Ordering::SeqCst) > 0 {
            DaemonState::Transcribing
        } else {
            DaemonState::Idle
        }
    }
}

pub fn run(args: ListenArgs) -> Result<()> {
    let mut config = Config::load()?;
    pipeline::apply_overrides(&mut config, &args.asr);
    let _lock = lock_single_instance()?;
    if duck::recover_stale() == Recovery::Restored {
        eprintln!("restored the output volume after an unclean exit");
    }
    check_permissions(&config, args.prompt_permissions)?;
    let pipeline = Pipeline::new(&config, args.asr.translates())?;

    let (events, inbox) = mpsc::channel();
    let on_signal = events.clone();
    let quitting = AtomicBool::new(false);
    ctrlc::set_handler(move || {
        if quitting.swap(true, Ordering::SeqCst) || on_signal.send(Event::Quit).is_err() {
            duck::restore_own();
            std::process::exit(130);
        }
    })?;
    let on_key = events.clone();
    let translate_key = config.translate_key();
    if config.translate.enabled && translate_key.is_none() {
        tracing::warn!("{}", translate::NO_OTHER_OPTION);
    }
    hotkey::watch(config.hotkey.key, translate_key, move |input, at| {
        let _ = on_key.send(Event::Hotkey(input, at));
    })?;

    let (jobs, queue) = mpsc::channel::<Job>();
    let pending = Arc::new(AtomicUsize::new(0));
    let unfinished = pending.clone();
    let output = config.output.clone();
    let history = Recorder::new(&config, HistorySource::Listen);
    let audio = config.audio.clone();
    let worker = std::thread::Builder::new()
        .name("transcribe".into())
        .spawn(move || work(pipeline, &history, queue, &unfinished, &output, &audio))?;

    // Declared after the lock, so the socket is gone before another instance can take over.
    let _socket = ipc::serve(&ipc::socket_path(), move |command| ask(&events, command))
        .inspect_err(|e| tracing::warn!("`rwasr toggle` and `status` will not work: {e:#}"));

    eprintln!("ready: {}. Escape cancels, Ctrl+C quits.", usage(&config));
    let mut session = Session {
        audio: config.audio,
        engine: config.asr.engine,
        machine: Machine::new(&config.hotkey),
        recording: None,
        translate: config.translate,
        always_translate: args.asr.translates(),
        translate_recording: args.asr.translates(),
        jobs,
        pending,
    };
    loop {
        let event = match session.machine.deadline() {
            Some(deadline) => {
                inbox.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            }
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let action = match event {
            Ok(Event::Hotkey(input, at)) => session.machine.input(input, at),
            Err(RecvTimeoutError::Timeout) => session.machine.tick(Instant::now()),
            Ok(Event::Ipc(command, reply)) => {
                let _ = reply.send(session.answer(command));
                None
            }
            Ok(Event::Quit) => break,
            Err(RecvTimeoutError::Disconnected) => bail!("all input sources stopped"),
        };
        if let Some(action) = action
            && let Err(e) = session.perform(action)
        {
            tracing::error!("{e:#}");
        }
        if worker.is_finished() {
            bail!("the transcription thread stopped");
        }
    }
    eprintln!("bye");
    Ok(())
}

/// Passes a command from a socket client to the event loop, which owns all state.
fn ask(events: &mpsc::Sender<Event>, command: ipc::Command) -> Reply {
    let (reply, answer) = mpsc::channel();
    if events.send(Event::Ipc(command, reply)).is_err() {
        return Reply::error("shutting down");
    }
    answer
        .recv_timeout(Duration::from_secs(5))
        .unwrap_or_else(|_| Reply::error("rwasr is busy, try again"))
}

fn work(
    mut pipeline: Pipeline,
    history: &Recorder,
    queue: mpsc::Receiver<Job>,
    unfinished: &AtomicUsize,
    output: &OutputConfig,
    audio: &AudioConfig,
) {
    for job in queue {
        if let Err(e) = handle(&mut pipeline, history, job, output) {
            tracing::error!("dictation failed: {e:#}");
            cue::play_configured(Cue::Cancel, audio);
        }
        unfinished.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle(
    pipeline: &mut Pipeline,
    history: &Recorder,
    job: Job,
    output: &OutputConfig,
) -> Result<()> {
    let Some(audio) = usable_audio(job.clip)? else {
        eprintln!("too short, ignored");
        return Ok(());
    };
    let outcome = pipeline.run_with_translate(&audio, job.translate)?;
    tracing::debug!("transcribed in {:.2?}", outcome.elapsed);
    if outcome.text.is_empty() {
        eprintln!("no speech recognized");
        return Ok(());
    }
    // Looked up first, as the app may quit. Recorded last, to not delay the text, and also if
    // pasting failed.
    let app = job.target.and_then(|pid| app_name(pid as u32));
    let delivered = deliver(&outcome.text, job.target, output);
    history.record(&outcome, audio.len(), app);
    delivered
}

fn deliver(text: &str, target: Option<i64>, output: &OutputConfig) -> Result<()> {
    match output.mode {
        OutputMode::Stdout => println!("{text}"),
        OutputMode::Clipboard => {
            paste::copy(text)?;
            eprintln!("copied to the clipboard");
        }
        OutputMode::Paste => match paste::insert(text, target, output)? {
            paste::Outcome::Pasted => eprintln!("pasted"),
            paste::Outcome::LeftOnClipboard(reason) => {
                tracing::warn!("not pasted: {reason}. The text is on the clipboard");
            }
        },
    }
    Ok(())
}

/// Two listeners would both answer the hotkey and paste twice.
fn lock_single_instance() -> Result<File> {
    let dir = paths::state_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let file = File::create(dir.join("listen.lock"))?;
    file.try_lock()
        .context("another `rwasr listen` is already running")?;
    Ok(file)
}

fn check_permissions(config: &Config, ask_for_all: bool) -> Result<()> {
    let in_service = service::is_this_process();
    let (holder, setup) = if in_service {
        (Holder::Service, "rwasr permissions --for-service")
    } else {
        (Holder::Terminal, "rwasr permissions")
    };
    let missing = permissions::missing(config);
    let ask = std::env::current_exe()
        .map_err(Into::into)
        .and_then(|bin| ReportFile::of(holder).update(Build::of(&bin)?, missing.clone()))
        .unwrap_or_else(|e| {
            tracing::warn!("not asking for permissions: {e:#}");
            false
        });

    let hotkey_blocked = missing.contains(&Permission::InputMonitoring)
        // A user starts a foreground run, so it cannot loop, and each terminal app has to be
        // registered. macOS itself shows this dialog only once per app.
        && !((ask || !in_service) && permissions::request_input_monitoring_prompt());
    if missing.contains(&Permission::Accessibility)
        && !(ask && permissions::request_accessibility_prompt())
    {
        tracing::warn!(
            "pasting needs Accessibility; run `{setup}`. Until then text goes to the clipboard"
        );
    }
    let microphone =
        (ask && (in_service || ask_for_all) && missing.contains(&Permission::Microphone))
            .then(permissions::request_microphone_prompt);
    if hotkey_blocked {
        // The dialog would vanish with this process.
        if let Some(answer) = microphone {
            let _ = answer.recv_timeout(ANSWER_TIMEOUT);
        }
        bail!("the hotkey needs Input Monitoring; run `{setup}`");
    }
    Ok(())
}

fn usage(config: &Config) -> String {
    let hotkey = &config.hotkey;
    let key = match hotkey.key {
        HotkeyKey::RightOption => "right Option",
        HotkeyKey::LeftOption => "left Option",
        HotkeyKey::AnyOption => "Option",
    };
    let record = match hotkey.mode {
        HotkeyMode::Hybrid => format!("tap {key} to start and stop, or hold it while speaking"),
        HotkeyMode::Toggle => format!("tap {key} to start and stop"),
        HotkeyMode::Hold => format!("hold {key} while speaking"),
    };
    match translate::usage(config) {
        Some(translate) => format!("{record}; {translate}"),
        None => record,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HotkeyConfig;

    /// A session whose microphone does not exist, so nothing is ever recorded.
    fn session() -> Session {
        Session {
            audio: AudioConfig {
                input_device: "rwasr-test-no-such-device".into(),
                duck_percent: 0,
                cue_sounds: false,
                ..AudioConfig::default()
            },
            engine: EngineKind::SenseVoice,
            machine: Machine::new(&HotkeyConfig::default()),
            recording: None,
            translate: TranslateConfig::default(),
            always_translate: false,
            translate_recording: false,
            jobs: mpsc::channel().0,
            pending: Arc::default(),
        }
    }

    #[test]
    fn idle_commands_report_the_state() {
        let mut session = session();
        for command in [
            ipc::Command::Status,
            ipc::Command::Stop,
            ipc::Command::Cancel,
        ] {
            let reply = session.answer(command);
            assert!(reply.ok);
            assert_eq!(reply.state, Some(DaemonState::Idle));
            assert_eq!(reply.engine.as_deref(), Some("sensevoice"));
        }
        session.pending.store(1, Ordering::SeqCst);
        let state = session.answer(ipc::Command::Status).state;
        assert_eq!(state, Some(DaemonState::Transcribing));
    }

    #[test]
    fn translation_needs_opting_in_and_a_recording() {
        let mut session = session();
        let reply = session.answer(ipc::Command::Translate);
        assert!(!reply.ok);
        assert!(reply.error.unwrap().contains("rwasr translate setup"));
        session.translate.enabled = true;
        let reply = session.answer(ipc::Command::Translate);
        assert!(reply.ok);
        assert_eq!(
            (reply.state, reply.translating),
            (Some(DaemonState::Idle), None)
        );
        assert!(!session.translate_recording);
    }

    #[test]
    fn usage_names_the_translate_key_only_when_enabled() {
        let mut config = Config::default();
        assert!(!usage(&config).contains("translate"));
        config.translate.enabled = true;
        assert!(
            usage(&config).ends_with("; tap right Shift while recording to translate to English")
        );
        config.translate.target_language = "auto".into();
        assert!(usage(&config).ends_with("to translate between Chinese and English"));
        config.translate.key = crate::config::TranslateKey::OtherOption;
        config.hotkey.key = HotkeyKey::AnyOption;
        assert!(!usage(&config).contains("translate"));
    }

    #[test]
    #[ignore = "looks at the audio devices and the ducking state in XDG_STATE_HOME"]
    fn a_recording_that_cannot_start_is_reported_and_leaves_idle() {
        let mut session = session();
        for command in [ipc::Command::Toggle, ipc::Command::Start] {
            let reply = session.answer(command);
            assert!(!reply.ok);
            assert_eq!(reply.state, Some(DaemonState::Idle));
            assert!(reply.error.unwrap().contains("cannot record"));
            assert!(!session.machine.is_recording());
        }
    }
}

use super::{ACCESSIBILITY_SETTINGS, INPUT_MONITORING_SETTINGS, usable_audio};
use crate::audio::capture::RawClip;
use crate::audio::cue::{self, Cue};
use crate::audio::duck::{self, Recovery};
use crate::cli::ListenArgs;
use crate::config::{Config, HotkeyConfig, HotkeyKey, HotkeyMode, OutputConfig, OutputMode};
use crate::hotkey::{Action, Input, Machine};
use crate::paths;
use crate::pipeline::{self, Pipeline};
use crate::platform::macos::{hotkey, paste, permissions};
use crate::recorder::Recording;
use anyhow::{Context, Result, bail};
use std::fs::File;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

enum Event {
    Hotkey(Input, Instant),
    Quit,
}

/// A finished recording on its way to the transcription thread.
struct Job {
    clip: RawClip,
    target: Option<i64>,
}

pub fn run(args: ListenArgs) -> Result<()> {
    let mut config = Config::load()?;
    pipeline::apply_overrides(&mut config, &args.asr);
    let _lock = lock_single_instance()?;
    if duck::recover_stale() == Recovery::Restored {
        eprintln!("restored the output volume after an unclean exit");
    }
    check_permissions(&config)?;
    let pipeline = Pipeline::new(&config)?;

    let (events, inbox) = mpsc::channel();
    let on_signal = events.clone();
    let quitting = AtomicBool::new(false);
    ctrlc::set_handler(move || {
        if quitting.swap(true, Ordering::SeqCst) || on_signal.send(Event::Quit).is_err() {
            duck::restore_own();
            std::process::exit(130);
        }
    })?;
    hotkey::watch(config.hotkey.key, move |input, at| {
        let _ = events.send(Event::Hotkey(input, at));
    })?;

    let (jobs, queue) = mpsc::channel::<Job>();
    let output = config.output.clone();
    let cues = config.audio.cue_sounds;
    std::thread::Builder::new()
        .name("transcribe".into())
        .spawn(move || work(pipeline, queue, &output, cues))?;

    eprintln!(
        "ready: {}. Escape cancels, Ctrl+C quits.",
        usage(&config.hotkey)
    );
    let mut machine = Machine::new(&config.hotkey);
    let mut recording: Option<Recording> = None;
    loop {
        let event = match machine.deadline() {
            Some(deadline) => {
                inbox.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            }
            None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let action = match event {
            Ok(Event::Hotkey(input, at)) => machine.input(input, at),
            Err(RecvTimeoutError::Timeout) => machine.tick(Instant::now()),
            Ok(Event::Quit) => break,
            Err(RecvTimeoutError::Disconnected) => bail!("the hotkey thread stopped"),
        };
        match action {
            None => {}
            Some(Action::ToggleStart | Action::HoldStart) => {
                match Recording::start(&config.audio) {
                    Ok(started) => {
                        recording = Some(started);
                        eprintln!("recording…");
                    }
                    Err(e) => {
                        tracing::error!("cannot record: {e:#}");
                        machine.abandon_recording();
                    }
                }
            }
            Some(Action::ToggleStop | Action::HoldStop) => {
                if let Some(recording) = recording.take() {
                    let target = paste::frontmost_pid();
                    let clip = recording.stop();
                    jobs.send(Job { clip, target })
                        .context("the transcription thread stopped")?;
                }
            }
            Some(Action::Cancel) => {
                if let Some(recording) = recording.take() {
                    recording.cancel();
                    eprintln!("cancelled");
                }
            }
        }
    }
    drop(recording);
    eprintln!("bye");
    Ok(())
}

fn work(mut pipeline: Pipeline, queue: mpsc::Receiver<Job>, output: &OutputConfig, cues: bool) {
    for job in queue {
        if let Err(e) = handle(&mut pipeline, job, output) {
            tracing::error!("dictation failed: {e:#}");
            if cues {
                cue::play(Cue::Cancel);
            }
        }
    }
}

fn handle(pipeline: &mut Pipeline, job: Job, output: &OutputConfig) -> Result<()> {
    let Some(audio) = usable_audio(job.clip)? else {
        eprintln!("too short, ignored");
        return Ok(());
    };
    let start = Instant::now();
    let text = pipeline.run(&audio)?.text;
    tracing::debug!("transcribed in {:.2?}", start.elapsed());
    if text.is_empty() {
        eprintln!("no speech recognized");
        return Ok(());
    }
    match output.mode {
        OutputMode::Stdout => println!("{text}"),
        OutputMode::Clipboard => {
            paste::copy(&text)?;
            eprintln!("copied to the clipboard");
        }
        OutputMode::Paste => match paste::insert(&text, job.target, output)? {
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

fn check_permissions(config: &Config) -> Result<()> {
    if !permissions::input_monitoring_granted() && !permissions::request_input_monitoring() {
        bail!(
            "the hotkey needs Input Monitoring: allow your terminal in {INPUT_MONITORING_SETTINGS}, then restart it"
        );
    }
    if config.output.mode == OutputMode::Paste
        && !permissions::accessibility_granted()
        && !permissions::request_accessibility()
    {
        tracing::warn!(
            "pasting needs Accessibility: allow your terminal in {ACCESSIBILITY_SETTINGS}. Until then text goes to the clipboard"
        );
    }
    Ok(())
}

fn usage(hotkey: &HotkeyConfig) -> String {
    let key = match hotkey.key {
        HotkeyKey::RightOption => "right Option",
        HotkeyKey::LeftOption => "left Option",
        HotkeyKey::AnyOption => "Option",
    };
    match hotkey.mode {
        HotkeyMode::Hybrid => format!("tap {key} to start and stop, or hold it while speaking"),
        HotkeyMode::Toggle => format!("tap {key} to start and stop"),
        HotkeyMode::Hold => format!("hold {key} while speaking"),
    }
}

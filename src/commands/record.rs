use super::{translate, usable_audio};
use crate::audio::duck;
use crate::cli::RecordArgs;
use crate::config::Config;
use crate::history::{HistorySource, Recorder};
use crate::hotkey::{Action, Input, Machine};
use crate::pipeline::{self, Pipeline};
use crate::platform::macos::{hotkey, paste, permissions};
use crate::recorder::Recording;
use anyhow::{Context, Result};
use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::Instant;

enum Event {
    Stop,
    Hotkey(Input, Instant),
}

pub fn run(args: RecordArgs) -> Result<ExitCode> {
    let mut config = Config::load()?;
    pipeline::apply_overrides(&mut config, &args.asr);
    duck::recover_stale();
    // Loaded first, so that a missing model or key is reported before the user speaks.
    let mut pipeline = Pipeline::new(&config, args.asr.translates())?;

    let (events, inbox) = mpsc::channel();
    let on_signal = events.clone();
    ctrlc::set_handler(move || {
        // The receiver is gone once recording has ended: then the user wants out.
        if on_signal.send(Event::Stop).is_err() {
            duck::restore_own();
            std::process::exit(130);
        }
    })?;
    let with_hotkey = permissions::input_monitoring_granted();
    if with_hotkey {
        let events = events.clone();
        hotkey::watch(
            config.hotkey.key,
            config.translate_key(),
            move |input, at| {
                let _ = events.send(Event::Hotkey(input, at));
            },
        )?;
    }

    let recording = Recording::start(&config.audio)?;
    let with_enter = std::io::stdin().is_terminal();
    if with_enter {
        std::thread::spawn(move || {
            let _ = std::io::stdin().read_line(&mut String::new());
            let _ = events.send(Event::Stop);
        });
    }
    let mut ways = vec!["Ctrl+C"];
    if with_enter {
        ways.insert(0, "Enter");
    }
    if with_hotkey {
        ways.push("the Option hotkey");
    }
    eprintln!("recording… stop with {}", ways.join(", "));
    if let Some(usage) = translate::usage(&config).filter(|_| with_hotkey) {
        eprintln!("{usage}");
    }

    let mut translating = args.asr.translates();
    let mut machine = Machine::already_recording(&config.hotkey);
    let cancelled = loop {
        match inbox.recv().context("lost all input sources")? {
            Event::Stop => break false,
            Event::Hotkey(input, at) => match machine.input(input, at) {
                Some(Action::Cancel) => break true,
                Some(Action::ToggleTranslate) => {
                    translating = !translating;
                    translate::announce(translating, &config.translate);
                }
                Some(_) => break false,
                None => {}
            },
        }
    };
    drop(inbox);
    if cancelled {
        recording.cancel();
        eprintln!("cancelled");
        return Ok(ExitCode::from(130));
    }
    let Some(audio) = usable_audio(recording.stop())? else {
        eprintln!("too short, nothing recorded");
        return Ok(ExitCode::FAILURE);
    };
    eprintln!("transcribing…");
    let outcome = pipeline.run_with_translate(&audio, translating)?;
    let text = &outcome.text;
    if text.is_empty() {
        eprintln!("no speech recognized");
        return Ok(ExitCode::FAILURE);
    }
    println!("{text}");
    Recorder::new(&config, HistorySource::Record).record(&outcome, audio.len(), None);
    if args.copy {
        paste::copy(text)?;
        eprintln!("copied to the clipboard");
    }
    Ok(ExitCode::SUCCESS)
}

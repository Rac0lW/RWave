mod api_key;
mod config;
mod cue;
mod doctor;
mod history;
mod init;
mod listen;
mod model;
mod permissions;
mod polish;
mod record;
mod service;
mod sign;
mod status;
mod toggle;
mod transcribe;
mod translate;

use crate::asr::SAMPLE_RATE;
use crate::audio::capture::RawClip;
use crate::cli::{Command, HistoryCommand, PolishCommand, TranslateCommand};
use crate::platform::macos::permissions::{MicrophoneAccess, microphone_access};
use crate::service::Service;
use crate::theme::{self, NextStep, Theme};
use anyhow::{Result, bail};
use std::fmt::Display;
use std::process::ExitCode;

pub fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Init => init::run()?,
        Command::Config(command) => config::run(command)?,
        Command::Model(command) => model::run(command)?,
        Command::Cue(command) => cue::run(command)?,
        Command::Polish { command } => {
            polish::run(command.unwrap_or(PolishCommand::Status))?;
        }
        Command::Translate { command } => {
            translate::run(command.unwrap_or(TranslateCommand::Status))?;
        }
        Command::Transcribe(args) => transcribe::run(args)?,
        Command::Record(args) => return record::run(args),
        Command::Listen(args) => listen::run(args)?,
        Command::Toggle(args) => toggle::run(&args)?,
        Command::Status { json } => status::run(json)?,
        Command::Service(command) => service::run(command)?,
        Command::History { list, command } => {
            history::run(command.unwrap_or(HistoryCommand::List(list)))?;
        }
        Command::Permissions(args) => permissions::run(args)?,
        Command::Sign(args) => sign::run(args)?,
        Command::Doctor { check_api } => return doctor::run(check_api),
    }
    Ok(ExitCode::SUCCESS)
}

fn confirm(prompt: &str, default: bool) -> Result<bool> {
    Ok(dialoguer::Confirm::with_theme(&theme::prompts())
        .with_prompt(prompt)
        .default(default)
        .interact()?)
}

fn select<T: Display>(prompt: &str, items: &[T], default: usize) -> Result<usize> {
    Ok(dialoguer::Select::with_theme(&theme::prompts())
        .with_prompt(prompt)
        .items(items)
        .default(default)
        .interact()?)
}

/// Reads a plain line: `interact_text` loses characters of a pasted text.
fn input(prompt: &str, default: &str, check: fn(&str) -> Result<()>) -> Result<String> {
    let prompts = theme::prompts();
    let mut input = dialoguer::Input::<String>::with_theme(&prompts)
        .with_prompt(prompt)
        .validate_with(move |text: &String| check(text.trim()).map_err(|e| format!("{e:#}")));
    if !default.is_empty() {
        input = input.default(default.to_owned());
    }
    Ok(input.interact()?.trim().to_owned())
}

/// Needed after a config change, if there is a background service.
fn restart_step() -> Option<NextStep> {
    let installed = Service::current().plist().is_file();
    installed.then(|| {
        (
            "rwave service restart".into(),
            "apply it to the background service",
        )
    })
}

fn print_next(steps: &[NextStep]) {
    eprint!("{}", Theme::stderr().checklist("Next", steps));
}

/// Shorter clips are accidental key presses.
const MIN_SAMPLES: usize = SAMPLE_RATE as usize / 5;

/// Prepares a finished recording for the engine. `Ok(None)` means it is too short to hold speech.
fn usable_audio(clip: RawClip) -> Result<Option<Vec<f32>>> {
    if clip.is_digital_silence() && microphone_access() == MicrophoneAccess::Blocked {
        bail!("microphone access is denied; run `rwave permissions`");
    }
    let audio = clip.into_16k()?;
    Ok((audio.len() >= MIN_SAMPLES).then_some(audio))
}

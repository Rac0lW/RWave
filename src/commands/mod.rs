mod config;
mod cue;
mod doctor;
mod history;
mod init;
mod listen;
mod model;
mod permissions;
mod record;
mod service;
mod sign;
mod status;
mod toggle;
mod transcribe;

use crate::asr::SAMPLE_RATE;
use crate::audio::capture::RawClip;
use crate::cli::{Command, HistoryCommand};
use crate::platform::macos::permissions::{MicrophoneAccess, microphone_access};
use crate::theme;
use anyhow::{Result, bail};
use std::process::ExitCode;

pub fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Init => init::run()?,
        Command::Config(command) => config::run(command)?,
        Command::Model(command) => model::run(command)?,
        Command::Cue(command) => cue::run(command)?,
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

/// Shorter clips are accidental key presses.
const MIN_SAMPLES: usize = SAMPLE_RATE as usize / 5;

/// Prepares a finished recording for the engine. `Ok(None)` means it is too short to hold speech.
fn usable_audio(clip: RawClip) -> Result<Option<Vec<f32>>> {
    if clip.is_digital_silence() && microphone_access() == MicrophoneAccess::Blocked {
        bail!("microphone access is denied; run `rwasr permissions`");
    }
    let audio = clip.into_16k()?;
    Ok((audio.len() >= MIN_SAMPLES).then_some(audio))
}

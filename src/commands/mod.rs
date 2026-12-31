mod config;
mod doctor;
mod init;
mod listen;
mod model;
mod record;
mod service;
mod status;
mod toggle;
mod transcribe;

use crate::asr::SAMPLE_RATE;
use crate::audio::capture::RawClip;
use crate::cli::Command;
use crate::platform::macos::permissions::{self, MicrophoneAccess};
use anyhow::{Result, bail};
use std::process::ExitCode;

pub fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Init => init::run()?,
        Command::Config(command) => config::run(command)?,
        Command::Model(command) => model::run(command)?,
        Command::Transcribe(args) => transcribe::run(args)?,
        Command::Record(args) => return record::run(args),
        Command::Listen(args) => listen::run(args)?,
        Command::Toggle(args) => toggle::run(&args)?,
        Command::Status { json } => status::run(json)?,
        Command::Service(command) => service::run(command)?,
        Command::Doctor { check_api } => return doctor::run(check_api),
    }
    Ok(ExitCode::SUCCESS)
}

/// Shorter clips are accidental key presses.
const MIN_SAMPLES: usize = SAMPLE_RATE as usize / 5;

/// Prepares a finished recording for the engine. `Ok(None)` means it is too short to hold speech.
fn usable_audio(clip: RawClip) -> Result<Option<Vec<f32>>> {
    if clip.is_digital_silence() && permissions::microphone_access() == MicrophoneAccess::Blocked {
        bail!(
            "microphone access is denied; allow it in {}",
            MICROPHONE_SETTINGS
        );
    }
    let audio = clip.into_16k()?;
    Ok((audio.len() >= MIN_SAMPLES).then_some(audio))
}

const MICROPHONE_SETTINGS: &str = "System Settings > Privacy & Security > Microphone";
const INPUT_MONITORING_SETTINGS: &str = "System Settings > Privacy & Security > Input Monitoring";
const ACCESSIBILITY_SETTINGS: &str = "System Settings > Privacy & Security > Accessibility";

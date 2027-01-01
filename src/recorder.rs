use crate::audio::capture::{COLLECT_INTERVAL, Capture, RawClip};
use crate::audio::cue::{self, Cue};
use crate::audio::duck::DuckGuard;
use crate::config::AudioConfig;
use anyhow::Result;
use std::time::Duration;

/// How long the end of a cue can take to get from the speakers through the microphone's buffers to
/// the collector.
const CUE_TAIL: Duration = Duration::from_millis(20).saturating_add(COLLECT_INTERVAL);

/// One microphone recording with its cues and ducking. The order matters: cues must be heard at
/// full volume and must not end up in the recording.
pub struct Recording {
    // Declared first so that an abnormal drop also stops the microphone before restoring volume.
    capture: Capture,
    duck: Option<DuckGuard>,
    config: AudioConfig,
}

impl Recording {
    pub fn start(config: &AudioConfig) -> Result<Self> {
        cue::play_configured(Cue::Start, config);
        let duck = DuckGuard::engage(config.duck_percent);
        match Capture::start(&config.input_device) {
            Ok(capture) => Ok(Self {
                capture,
                duck,
                config: config.clone(),
            }),
            Err(e) => {
                drop(duck);
                cue::play_configured(Cue::Cancel, config);
                Err(e)
            }
        }
    }

    /// Tells by ear that translation was switched. The microphone is deaf and the output at full
    /// volume meanwhile, so nothing said during the cue is recorded.
    pub fn play_translate_cue(&mut self, on: bool) {
        if cue::is_silent(Cue::Translate, &self.config) {
            return;
        }
        self.capture.set_muted(true);
        let was_ducked = self.duck.take().is_some();
        cue::play_translate(on, &self.config);
        if was_ducked {
            self.duck = DuckGuard::engage(self.config.duck_percent);
        }
        std::thread::sleep(CUE_TAIL);
        self.capture.set_muted(false);
    }

    pub fn stop(self) -> RawClip {
        self.end(Cue::Stop)
    }

    pub fn cancel(self) {
        self.end(Cue::Cancel);
    }

    fn end(self, cue: Cue) -> RawClip {
        let clip = self.capture.finish();
        drop(self.duck);
        cue::play_configured(cue, &self.config);
        clip
    }
}

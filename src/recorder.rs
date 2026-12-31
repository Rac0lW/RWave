use crate::audio::capture::{Capture, RawClip};
use crate::audio::cue::{self, Cue};
use crate::audio::duck::DuckGuard;
use crate::config::AudioConfig;
use anyhow::Result;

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

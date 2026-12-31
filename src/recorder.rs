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
    cues: bool,
}

impl Recording {
    pub fn start(config: &AudioConfig) -> Result<Self> {
        let cues = config.cue_sounds;
        if cues {
            cue::play(Cue::Start);
        }
        let duck = DuckGuard::engage(config.duck_percent);
        match Capture::start(&config.input_device) {
            Ok(capture) => Ok(Self {
                capture,
                duck,
                cues,
            }),
            Err(e) => {
                drop(duck);
                if cues {
                    cue::play(Cue::Cancel);
                }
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
        if self.cues {
            cue::play(cue);
        }
        clip
    }
}

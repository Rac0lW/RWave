//! Lowers the output volume while recording and puts it back, even after a crash: what to restore
//! is on disk before the volume changes.
use crate::paths;
use crate::platform::macos::audio_output::OutputDevice;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A volume this close to the one we set was not changed by the user in the meantime.
const UNCHANGED_TOLERANCE: f32 = 0.02;
/// Without a volume control the only choices are silence or nothing. Mute only if the user asked
/// for near silence.
const MUTE_FROM_PERCENT: u8 = 90;

pub trait Output {
    fn uid(&self) -> &str;
    /// `None` if the device has no settable volume (HDMI, DisplayPort).
    fn volume(&self) -> Option<f32>;
    fn set_volume(&self, volume: f32) -> Result<()>;
    /// `None` if the device has no settable mute switch.
    fn muted(&self) -> Option<bool>;
    fn set_muted(&self, muted: bool) -> Result<()>;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DuckState {
    pub device_uid: String,
    pub original_volume: f32,
    pub ducked_volume: f32,
    pub muted_fallback: bool,
    /// The rwave process that is recording.
    pub pid: u32,
}

pub fn state_path() -> PathBuf {
    paths::state_dir().join("duck_state.json")
}

pub fn ducked_volume(current: f32, percent: u8) -> f32 {
    let keep = 1.0 - f32::from(percent.min(100)) / 100.0;
    (current * keep).clamp(0.0, current.max(0.0))
}

/// Keeps the default output ducked until dropped.
pub struct DuckGuard(());

impl DuckGuard {
    /// Returns `None` if there is nothing to duck. Failing to duck never blocks a recording.
    pub fn engage(percent: u8) -> Option<Self> {
        let path = state_path();
        if let Ok(Some(state)) = read_state(&path)
            && owner_is_alive(state.pid)
        {
            tracing::debug!("another rwave process is already ducking the output");
            return None;
        }
        recover_stale();
        let engaged = OutputDevice::default_output()
            .and_then(|output| engage(&output, percent, &path, std::process::id()));
        match engaged {
            Ok(true) => Some(Self(())),
            Ok(false) => None,
            Err(e) => {
                tracing::warn!("cannot duck the output volume: {e:#}");
                None
            }
        }
    }
}

impl Drop for DuckGuard {
    fn drop(&mut self) {
        restore_own();
    }
}

/// Restores what this process ducked, if anything. Safe to call from the signal thread.
pub fn restore_own() {
    let own = std::process::id();
    if let Err(e) = recover(&state_path(), |pid| pid == own, find_output) {
        tracing::warn!("cannot restore the output volume: {e:#}");
    }
}

/// Restores what a crashed or killed rwave left ducked.
pub fn recover_stale() -> Recovery {
    recover(&state_path(), |pid| !owner_is_alive(pid), find_output).unwrap_or_else(|e| {
        tracing::warn!("cannot restore the output volume after a crash: {e:#}");
        Recovery::Failed
    })
}

fn find_output(uid: &str) -> Option<OutputDevice> {
    OutputDevice::by_uid(uid)
}

/// Whether another running rwave process has this id. Process ids get reused, so the executable's
/// name must match too.
fn owner_is_alive(pid: u32) -> bool {
    pid != std::process::id()
        && crate::platform::macos::process_path(pid)
            .is_some_and(|path| path.file_name() == Some("rwave".as_ref()))
}

fn read_state(path: &Path) -> Result<Option<DuckState>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    match serde_json::from_slice(&bytes) {
        Ok(state) => Ok(Some(state)),
        Err(e) => {
            tracing::warn!("discarding unreadable {}: {e}", path.display());
            std::fs::remove_file(path)?;
            Ok(None)
        }
    }
}

fn engage(output: &impl Output, percent: u8, path: &Path, pid: u32) -> Result<bool> {
    let state = |original, ducked, muted_fallback| DuckState {
        device_uid: output.uid().to_owned(),
        original_volume: original,
        ducked_volume: ducked,
        muted_fallback,
        pid,
    };
    let state = match output.volume() {
        Some(current) => {
            let target = ducked_volume(current, percent);
            if target >= current {
                return Ok(false);
            }
            state(current, target, false)
        }
        None if percent >= MUTE_FROM_PERCENT && output.muted() == Some(false) => {
            state(1.0, 0.0, true)
        }
        None => return Ok(false),
    };
    paths::write_atomic(path, &serde_json::to_vec_pretty(&state)?)?;
    let changed = if state.muted_fallback {
        output.set_muted(true)
    } else {
        output.set_volume(state.ducked_volume)
    };
    if let Err(e) = changed {
        std::fs::remove_file(path)?;
        return Err(e);
    }
    Ok(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    /// No leftover state, or it belongs to a running process.
    Nothing,
    Restored,
    /// The user changed the volume since, so it was left alone.
    UserChanged,
    /// The device is unplugged. The state is kept for the next start.
    DeviceMissing,
    Failed,
}

fn recover<O: Output>(
    path: &Path,
    is_ours: impl Fn(u32) -> bool,
    find: impl Fn(&str) -> Option<O>,
) -> Result<Recovery> {
    let Some(state) = read_state(path)?.filter(|s| is_ours(s.pid)) else {
        return Ok(Recovery::Nothing);
    };
    let Some(output) = find(&state.device_uid) else {
        return Ok(Recovery::DeviceMissing);
    };
    let outcome = if state.muted_fallback {
        if output.muted() == Some(true) {
            output.set_muted(false)?;
            Recovery::Restored
        } else {
            Recovery::UserChanged
        }
    } else {
        match output.volume() {
            Some(now) if (now - state.ducked_volume).abs() <= UNCHANGED_TOLERANCE => {
                output.set_volume(state.original_volume)?;
                Recovery::Restored
            }
            _ => Recovery::UserChanged,
        }
    };
    std::fs::remove_file(path)?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        volume: Cell<Option<f32>>,
        muted: Cell<Option<bool>>,
        state_file: PathBuf,
        broken: bool,
    }

    impl Fake {
        fn new(volume: Option<f32>, muted: Option<bool>, dir: &Path) -> Self {
            Self {
                volume: Cell::new(volume),
                muted: Cell::new(muted),
                state_file: dir.join("state.json"),
                broken: false,
            }
        }
        fn recover(&self) -> Recovery {
            recover(&self.state_file, |_| true, |_| Some(self)).unwrap()
        }
    }

    impl Output for &Fake {
        fn uid(&self) -> &str {
            "fake"
        }
        fn volume(&self) -> Option<f32> {
            self.volume.get()
        }
        fn set_volume(&self, volume: f32) -> Result<()> {
            assert!(
                self.state_file.exists(),
                "volume changed without a state file"
            );
            anyhow::ensure!(!self.broken, "device error");
            self.volume.set(Some(volume));
            Ok(())
        }
        fn muted(&self) -> Option<bool> {
            self.muted.get()
        }
        fn set_muted(&self, muted: bool) -> Result<()> {
            assert!(
                self.state_file.exists(),
                "mute changed without a state file"
            );
            self.muted.set(Some(muted));
            Ok(())
        }
    }

    fn duck(fake: &Fake, percent: u8) -> bool {
        engage(&fake, percent, &fake.state_file, 1).unwrap()
    }

    #[test]
    fn ducking_math_never_raises() {
        assert!((ducked_volume(0.5, 99) - 0.005).abs() < 1e-6);
        assert_eq!(ducked_volume(0.8, 0), 0.8);
        assert_eq!(ducked_volume(0.8, 100), 0.0);
        assert_eq!(ducked_volume(0.8, 255), 0.0);
        for v in 0..=100 {
            for p in 0..=100 {
                let v = v as f32 / 100.0;
                assert!((0.0..=v).contains(&ducked_volume(v, p)));
            }
        }
    }

    #[test]
    fn duck_then_restore() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.6), None, dir.path());
        assert!(duck(&fake, 99));
        assert!((fake.volume.get().unwrap() - 0.006).abs() < 1e-6);
        assert_eq!(fake.recover(), Recovery::Restored);
        assert_eq!(fake.volume.get(), Some(0.6));
        assert!(!fake.state_file.exists());
        assert_eq!(fake.recover(), Recovery::Nothing);
    }

    #[test]
    fn manual_volume_change_is_respected() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.6), None, dir.path());
        duck(&fake, 99);
        fake.volume.set(Some(0.3));
        assert_eq!(fake.recover(), Recovery::UserChanged);
        assert_eq!(fake.volume.get(), Some(0.3));
        assert!(!fake.state_file.exists());
    }

    #[test]
    fn small_drift_still_restores() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.6), None, dir.path());
        duck(&fake, 99);
        fake.volume.set(Some(0.02));
        assert_eq!(fake.recover(), Recovery::Restored);
    }

    #[test]
    fn device_without_volume_is_muted_or_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(None, Some(false), dir.path());
        assert!(!duck(&fake, 50));
        assert!(duck(&fake, 99));
        assert_eq!(fake.muted.get(), Some(true));
        assert_eq!(fake.recover(), Recovery::Restored);
        assert_eq!(fake.muted.get(), Some(false));

        fake.muted.set(Some(true));
        assert!(!duck(&fake, 99));
        fake.muted.set(None);
        assert!(!duck(&fake, 99));
    }

    #[test]
    fn nothing_to_duck_leaves_no_state() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.0), None, dir.path());
        assert!(!duck(&fake, 99));
        fake.volume.set(Some(0.5));
        assert!(!duck(&fake, 0));
        assert!(!fake.state_file.exists());
    }

    #[test]
    fn failed_duck_leaves_no_state() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = Fake::new(Some(0.5), None, dir.path());
        fake.broken = true;
        assert!(engage(&&fake, 99, &fake.state_file, 1).is_err());
        assert!(!fake.state_file.exists());
    }

    #[test]
    fn state_of_a_running_owner_or_missing_device_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.6), None, dir.path());
        duck(&fake, 99);
        let path = &fake.state_file;
        let outcome = recover(path, |_| false, |_| Some(&fake)).unwrap();
        assert_eq!(outcome, Recovery::Nothing);
        let outcome = recover(path, |_| true, |_| None::<&Fake>).unwrap();
        assert_eq!(outcome, Recovery::DeviceMissing);
        assert!(path.exists());
        assert_eq!(fake.recover(), Recovery::Restored);
    }

    #[test]
    fn corrupt_state_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::new(Some(0.6), None, dir.path());
        std::fs::write(&fake.state_file, "{half").unwrap();
        assert_eq!(fake.recover(), Recovery::Nothing);
        assert!(!fake.state_file.exists());
    }

    #[test]
    fn dead_and_reused_pids_are_not_owners() {
        assert!(!owner_is_alive(1), "launchd is not rwave");
        assert!(!owner_is_alive(u32::MAX >> 1));
    }

    #[test]
    #[ignore = "briefly ducks the real default output device"]
    fn ducks_and_restores_the_real_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let device = OutputDevice::default_output().unwrap();
        let before = device.volume().expect("device has a volume control");
        assert!(
            engage(&device, 99, &path, 1).unwrap(),
            "volume is already 0"
        );
        let during = device.volume().unwrap();
        let outcome = recover(&path, |_| true, find_output).unwrap();
        let after = device.volume().unwrap();
        println!("before {before}, ducked {during}, after {after}");
        assert_eq!(outcome, Recovery::Restored);
        assert!(during <= before * 0.01 + UNCHANGED_TOLERANCE);
        assert!((after - before).abs() < 0.01);
        assert!(find_output("no-such-device").is_none());
    }
}

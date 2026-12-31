use crate::config::{Config, OutputMode};
use anyhow::{Context, Result, bail};
use block2::RcBlock;
use objc2::runtime::Bool;
use objc2::{class, msg_send};
use objc2_core_graphics::{
    CGPreflightListenEventAccess, CGPreflightPostEventAccess, CGRequestListenEventAccess,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Microphone,
    InputMonitoring,
    Accessibility,
}

impl Permission {
    pub const ALL: [Self; 3] = [Self::Microphone, Self::InputMonitoring, Self::Accessibility];

    pub fn name(self) -> &'static str {
        match self {
            Self::Microphone => "Microphone",
            Self::InputMonitoring => "Input Monitoring",
            Self::Accessibility => "Accessibility",
        }
    }

    pub fn purpose(self) -> &'static str {
        match self {
            Self::Microphone => "recording",
            Self::InputMonitoring => "the hotkey",
            Self::Accessibility => "pasting",
        }
    }

    pub fn settings_url(self) -> &'static str {
        match self {
            Self::Microphone => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
            }
            Self::InputMonitoring => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            Self::Accessibility => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
            }
        }
    }

    /// For this process, or for the terminal app that macOS holds responsible for it.
    pub fn granted(self) -> bool {
        match self {
            Self::Microphone => microphone_access() == MicrophoneAccess::Granted,
            Self::InputMonitoring => input_monitoring_granted(),
            Self::Accessibility => accessibility_granted(),
        }
    }

    /// Without pasting there is no use for Accessibility.
    pub fn needed(self, config: &Config) -> bool {
        self != Self::Accessibility || config.output.mode == OutputMode::Paste
    }

    pub fn open_settings(self) -> Result<()> {
        open(&["-u", self.settings_url()])
    }
}

/// Permissions that `config` needs and this process lacks.
pub fn missing(config: &Config) -> Vec<Permission> {
    Permission::ALL
        .into_iter()
        .filter(|p| p.needed(config) && !p.granted())
        .collect()
}

/// Selects a program in Finder, from where it can be dragged into a System Settings list.
pub fn reveal_in_finder(path: &Path) -> Result<()> {
    open(&["-R", path.to_str().context("the path is not UTF-8")?])
}

fn open(args: &[&str]) -> Result<()> {
    let status = Command::new("/usr/bin/open")
        .args(args)
        .status()
        .context("running open")?;
    if !status.success() {
        bail!("`open {}` failed: {status}", args.join(" "));
    }
    Ok(())
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static NSString;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: &NSDictionary<NSString, NSNumber>) -> u8;
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn IsSecureEventInputEnabled() -> u8;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

pub fn input_monitoring_granted() -> bool {
    CGPreflightListenEventAccess()
}

/// Shows the system dialog and lists the program under Input Monitoring. Returns whether access is
/// granted now.
pub fn request_input_monitoring_prompt() -> bool {
    CGRequestListenEventAccess()
}

/// Whether synthesized key presses reach other apps.
pub fn accessibility_granted() -> bool {
    // SAFETY: takes no arguments and only reads the caller's trust status.
    unsafe { AXIsProcessTrusted() != 0 || CGPreflightPostEventAccess() }
}

/// Shows the system dialog and lists the program under Accessibility. Returns whether access is
/// granted now. Unlike Input Monitoring, macOS shows this dialog on every call.
pub fn request_accessibility_prompt() -> bool {
    accessibility_trusted(true)
}

fn accessibility_trusted(prompt: bool) -> bool {
    // SAFETY: an immutable constant exported by ApplicationServices.
    let key = unsafe { kAXTrustedCheckOptionPrompt };
    let options = NSDictionary::from_slices(&[key], &[&*NSNumber::new_bool(prompt)]);
    // SAFETY: NSDictionary is toll-free bridged to the CFDictionary that this expects, and a
    // boolean NSNumber to CFBoolean.
    unsafe { AXIsProcessTrustedWithOptions(&options) != 0 }
}

/// Shows the system dialog if macOS has never asked, without waiting for the answer. The receiver
/// yields the answer, or ends at once if there is nothing to ask. The dialog goes away if this
/// process exits.
pub fn request_microphone_prompt() -> Receiver<bool> {
    let (answer, receiver) = mpsc::channel();
    if microphone_access() == MicrophoneAccess::NotAskedYet {
        let done = RcBlock::new(move |granted: Bool| {
            let _ = answer.send(granted.as_bool());
        });
        // SAFETY: the class and selector exist since macOS 10.14. The block has the documented
        // signature, is copied by the callee, and its captured sender may be used on any thread.
        let () = unsafe {
            msg_send![class!(AVCaptureDevice), requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*done]
        };
    }
    receiver
}

/// True while a password field (or an app that forgot to turn it off) blocks key events.
pub fn secure_input_active() -> bool {
    // SAFETY: takes no arguments and only reads session state.
    unsafe { IsSecureEventInputEnabled() != 0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicrophoneAccess {
    NotAskedYet,
    Blocked,
    Granted,
}

pub fn microphone_access() -> MicrophoneAccess {
    // SAFETY: the class and selector exist since macOS 10.14; the result is an NSInteger enum.
    let status: isize = unsafe {
        msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio]
    };
    match status {
        0 => MicrophoneAccess::NotAskedYet,
        3 => MicrophoneAccess::Granted,
        _ => MicrophoneAccess::Blocked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_permission_opens_its_own_settings_pane() {
        let panes = Permission::ALL.map(|p| p.settings_url().split_once('?').unwrap());
        let base = "x-apple.systempreferences:com.apple.preference.security";
        assert_eq!(
            panes,
            [
                (base, "Privacy_Microphone"),
                (base, "Privacy_ListenEvent"),
                (base, "Privacy_Accessibility"),
            ]
        );
    }

    /// Everything about the requests that can be checked without opening a dialog.
    #[test]
    fn request_calls_match_the_system_interfaces() {
        // SAFETY: takes no arguments and only reads the caller's trust status.
        let trusted = unsafe { AXIsProcessTrusted() != 0 };
        assert_eq!(accessibility_trusted(false), trusted);
        class!(AVCaptureDevice)
            .metaclass()
            .verify_sel::<(&NSString, &block2::Block<dyn Fn(Bool)>), ()>(objc2::sel!(
                requestAccessForMediaType:completionHandler:
            ))
            .unwrap();
    }

    #[test]
    fn accessibility_is_only_needed_for_pasting() {
        let mut config = Config::default();
        assert!(Permission::ALL.iter().all(|p| p.needed(&config)));
        config.output.mode = OutputMode::Clipboard;
        assert!(!Permission::Accessibility.needed(&config));
        assert!(Permission::InputMonitoring.needed(&config));
    }
}

use objc2::{class, msg_send};
use objc2_core_graphics::{
    CGPreflightListenEventAccess, CGPreflightPostEventAccess, CGRequestListenEventAccess,
    CGRequestPostEventAccess,
};
use objc2_foundation::NSString;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> u8;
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

/// Shows the system prompt the first time. Returns whether access is granted now.
pub fn request_input_monitoring() -> bool {
    CGRequestListenEventAccess()
}

/// Whether synthesized key presses reach other apps.
pub fn accessibility_granted() -> bool {
    // SAFETY: takes no arguments and only reads the caller's trust status.
    unsafe { AXIsProcessTrusted() != 0 || CGPreflightPostEventAccess() }
}

pub fn request_accessibility() -> bool {
    CGRequestPostEventAccess()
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

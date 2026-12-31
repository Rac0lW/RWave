pub mod audio_output;
pub mod hotkey;
pub mod paste;
pub mod permissions;

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// Executable of a running process. `None` if there is no such process.
pub fn process_path(pid: u32) -> Option<PathBuf> {
    let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the pointer and length describe `buf`.
    let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| PathBuf::from(OsStr::from_bytes(&buf[..n as usize])))
}

/// Name of the app that a process belongs to, such as `Safari`.
pub fn app_name(pid: u32) -> Option<String> {
    app_name_from(&process_path(pid)?)
}

fn app_name_from(executable: &Path) -> Option<String> {
    // The outermost bundle: helpers have bundles of their own inside the app's.
    let bundle = executable
        .iter()
        .map(Path::new)
        .find(|part| part.extension().is_some_and(|e| e == "app"))
        .and_then(Path::file_stem);
    let name = bundle.or(executable.file_name())?;
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_are_named_after_their_app() {
        for (path, name) in [
            (
                "/System/Applications/Notes.app/Contents/MacOS/Notes",
                "Notes",
            ),
            (
                "/Applications/Google Chrome.app/Contents/Frameworks/H.app/Contents/MacOS/H",
                "Google Chrome",
            ),
            ("/usr/local/bin/alacritty", "alacritty"),
        ] {
            assert_eq!(app_name_from(Path::new(path)).as_deref(), Some(name));
        }
    }
}

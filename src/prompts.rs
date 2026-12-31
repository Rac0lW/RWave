//! Remembers which build has already asked for permissions. launchd restarts a service that lacks
//! them every few seconds, and each start must not open the system dialogs again.
use crate::paths;
use crate::platform::macos::permissions::Permission;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// macOS keeps the permissions of the service apart from those of a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Service,
    Terminal,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Build {
    pub path: PathBuf,
    inode: u64,
    size: u64,
    modified: i64,
}

impl Build {
    pub fn of(bin: &Path) -> Result<Self> {
        let context = || format!("reading {}", bin.display());
        let path = bin.canonicalize().with_context(context)?;
        let metadata = path.metadata().with_context(context)?;
        Ok(Self {
            path,
            inode: metadata.ino(),
            size: metadata.size(),
            modified: metadata.mtime(),
        })
    }
}

/// What `listen` found at its last start. `service install` reads it, because the permissions of
/// the service cannot be seen from a terminal.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub build: Build,
    pub pid: u32,
    pub missing: Vec<Permission>,
    prompted: bool,
}

pub struct ReportFile(PathBuf);

impl ReportFile {
    pub fn of(holder: Holder) -> Self {
        let name = match holder {
            Holder::Service => "permissions-service.json",
            Holder::Terminal => "permissions-terminal.json",
        };
        Self(paths::state_dir().join(name))
    }

    /// `None` if there is no report, or none that this version can read.
    pub fn read(&self) -> Option<Report> {
        serde_json::from_slice(&std::fs::read(&self.0).ok()?).ok()
    }

    /// Stores the state at this start. Returns whether to show the system dialogs: only if
    /// something is missing and this build has not asked before. On an error the caller must not
    /// ask, since the next start would not know about it.
    pub fn update(&self, build: Build, missing: Vec<Permission>) -> Result<bool> {
        let asked_before = self.read().is_some_and(|r| r.prompted && r.build == build);
        let ask = !missing.is_empty() && !asked_before;
        let report = Report {
            build,
            pid: std::process::id(),
            missing,
            prompted: ask || asked_before,
        };
        paths::write_atomic(&self.0, &serde_json::to_vec(&report)?)?;
        Ok(ask)
    }

    /// Lets the next start ask again.
    pub fn forget(&self) -> Result<()> {
        match std::fs::remove_file(&self.0) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(e).with_context(|| format!("removing {}", self.0.display()))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MISSING: [Permission; 1] = [Permission::Accessibility];

    #[test]
    fn a_restart_loop_asks_once_per_build() {
        let dir = tempfile::tempdir().unwrap();
        let file = ReportFile(dir.path().join("state/report.json"));
        let bin = dir.path().join("rwasr");
        std::fs::write(&bin, "build 1").unwrap();
        let start = |missing: &[Permission]| {
            let build = Build::of(&bin).unwrap();
            file.update(build, missing.to_vec()).unwrap()
        };

        assert!(!start(&[]), "nothing to ask for");
        assert!(start(&MISSING));
        for _ in 0..5 {
            assert!(!start(&MISSING));
        }
        assert!(!start(&[]));
        assert!(!start(&MISSING), "still the same build");
        assert_eq!(file.read().unwrap().missing, MISSING);

        std::fs::write(&bin, "a newer build 2").unwrap();
        assert!(start(&MISSING));
        assert!(!start(&MISSING));
        file.forget().unwrap();
        file.forget().unwrap();
        assert!(start(&MISSING));
    }

    #[test]
    fn a_damaged_report_is_replaced_and_an_unwritable_one_forbids_asking() {
        let dir = tempfile::tempdir().unwrap();
        let build = || Build::of(&std::env::current_exe().unwrap()).unwrap();
        let file = ReportFile(dir.path().join("report.json"));
        std::fs::write(&file.0, "{oops").unwrap();
        assert!(file.update(build(), MISSING.to_vec()).unwrap());
        assert!(!file.update(build(), MISSING.to_vec()).unwrap());

        let blocked = ReportFile(file.0.join("not-a-directory/report.json"));
        assert!(blocked.update(build(), MISSING.to_vec()).is_err());
    }
}

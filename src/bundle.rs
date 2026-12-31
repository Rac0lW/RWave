//! Downloads sherpa-onnx model archives and unpacks them without trusting their paths.
use crate::catalog::Bundle;
use crate::platform::macos::process_path;
use anyhow::{Context, Result, bail};
use bzip2::read::MultiBzDecoder;
use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use tar::{Archive, EntryType};

const RELEASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models";

/// Download address, behind the GitHub mirror from the environment if there is one.
pub fn url(bundle: &Bundle) -> Result<String> {
    let mirror = ["RWASR_GITHUB_MIRROR", "GITHUB_PROXY"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.trim().is_empty());
    url_through(mirror.as_deref(), bundle)
}

fn url_through(mirror: Option<&str>, bundle: &Bundle) -> Result<String> {
    let direct = format!("{RELEASE}/{}.tar.bz2", bundle.archive);
    let Some(mirror) = mirror.map(|m| m.trim().trim_end_matches('/')) else {
        return Ok(direct);
    };
    if !mirror.starts_with("https://") && !mirror.starts_with("http://") {
        bail!("the GitHub mirror `{mirror}` must start with https:// or http://");
    }
    Ok(format!("{mirror}/{direct}"))
}

/// Unpacks a `.tar.bz2` stream next to the final directory and moves it into place when complete,
/// so an interrupted or damaged download never looks installed.
pub fn install(bundle: &Bundle, archive: impl Read, models: &Path) -> Result<()> {
    remove_abandoned(bundle, models);
    let staging = models.join(format!(".{}.{}.part", bundle.id, std::process::id()));
    let result = (|| {
        std::fs::create_dir(&staging).with_context(|| format!("creating {}", staging.display()))?;
        unpack(archive, &staging)?;
        if let Some(missing) = bundle.missing_file(&staging) {
            bail!("the archive has no `{missing}`");
        }
        replace(&staging, &bundle.dir(models))
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result
}

/// Moves `staging` to `target`. The previous version comes back if that fails.
fn replace(staging: &Path, target: &Path) -> Result<()> {
    let old = staging.with_extension("old");
    let had_old = match std::fs::rename(target, &old) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e).with_context(|| format!("replacing {}", target.display())),
    };
    if let Err(e) = std::fs::rename(staging, target) {
        if had_old {
            std::fs::rename(&old, target)?;
        }
        return Err(e).with_context(|| format!("creating {}", target.display()));
    }
    if had_old {
        let _ = std::fs::remove_dir_all(&old);
    }
    Ok(())
}

/// A killed download leaves hundreds of megabytes behind.
fn remove_abandoned(bundle: &Bundle, models: &Path) {
    let prefix = format!(".{}.", bundle.id);
    for entry in std::fs::read_dir(models).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".part"))
            .and_then(|pid| pid.parse::<u32>().ok());
        if owner.is_some_and(|pid| pid == std::process::id() || process_path(pid).is_none()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Extracts regular files and directories into the empty directory `dest`, dropping the
/// archive's single top-level directory. Links are refused: with none on disk and no `..` in any
/// name, nothing can be written outside `dest`.
fn unpack(compressed: impl Read, dest: &Path) -> Result<()> {
    let mut archive = Archive::new(MultiBzDecoder::new(compressed));
    let mut top: Option<PathBuf> = None;
    for entry in archive.entries()? {
        let mut entry = entry.context("reading the archive")?;
        let path = entry.path()?.into_owned();
        let kind = entry.header().entry_type();
        if kind == EntryType::XGlobalHeader {
            continue;
        }
        let parts = safe_parts(&path)?;
        let Some((first, rest)) = parts.split_first() else {
            continue;
        };
        if *top.get_or_insert_with(|| first.into()) != Path::new(first) {
            bail!("unexpected archive layout: `{}`", path.display());
        }
        let target = dest.join(rest.iter().collect::<PathBuf>());
        match kind {
            EntryType::Directory => std::fs::create_dir_all(&target)?,
            EntryType::Regular if !rest.is_empty() => {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = File::create_new(&target)
                    .with_context(|| format!("creating {}", target.display()))?;
                std::io::copy(&mut entry, &mut file)
                    .with_context(|| format!("unpacking {}", path.display()))?;
                file.sync_all()?;
            }
            _ => bail!("refusing archive entry `{}` ({kind:?})", path.display()),
        }
    }
    // The tar reader stops at its end marker; reading on makes bzip2 verify the last checksum.
    std::io::copy(&mut archive.into_inner(), &mut std::io::sink())
        .context("the archive is damaged")?;
    Ok(())
}

fn safe_parts(path: &Path) -> Result<Vec<&std::ffi::OsStr>> {
    path.components()
        .filter(|part| *part != Component::CurDir)
        .map(|part| match part {
            Component::Normal(name) => Ok(name),
            _ => bail!("refusing unsafe archive path `{}`", path.display()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::SENSEVOICE;
    use bzip2::Compression;
    use bzip2::write::BzEncoder;
    use std::io::Write;

    /// Writes names straight into the header, because the tar crate refuses to build unsafe ones.
    fn tar_bz2(entries: &[(&str, EntryType, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(BzEncoder::new(Vec::new(), Compression::fast()));
        for (name, kind, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            if matches!(kind, EntryType::Symlink | EntryType::Link) {
                header.set_link_name("/tmp").unwrap();
            }
            header.set_cksum();
            tar.append(&header, *data).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    const FILE: EntryType = EntryType::Regular;
    const DIR: EntryType = EntryType::Directory;

    fn good() -> Vec<u8> {
        tar_bz2(&[
            ("./top/", DIR, b""),
            ("./top/model.int8.onnx", FILE, b"model"),
            ("top/tokens.txt", FILE, b"tokens"),
            ("top/test_wavs/en.wav", FILE, b"wav"),
        ])
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn installs_without_the_top_level_directory_and_replaces() {
        let models = tempfile::tempdir().unwrap();
        let target = SENSEVOICE.dir(models.path());
        assert!(!SENSEVOICE.installed(models.path()));
        install(&SENSEVOICE, &good()[..], models.path()).unwrap();
        assert!(SENSEVOICE.installed(models.path()));
        assert_eq!(
            names(&target),
            ["model.int8.onnx", "test_wavs", "tokens.txt"]
        );

        std::fs::write(target.join("stale"), "").unwrap();
        install(&SENSEVOICE, &good()[..], models.path()).unwrap();
        assert_eq!(std::fs::read(target.join("tokens.txt")).unwrap(), b"tokens");
        assert_eq!(
            names(&target),
            ["model.int8.onnx", "test_wavs", "tokens.txt"]
        );
        assert_eq!(names(models.path()), ["sensevoice-small"]);
    }

    #[test]
    fn unsafe_entries_are_refused_and_leave_nothing() {
        let cases: &[&[(&str, EntryType, &[u8])]] = &[
            &[("../evil", FILE, b"x")],
            &[("top/../../evil", FILE, b"x")],
            &[("top/a/../../../evil", FILE, b"x")],
            &[("/tmp/rwasr-evil", FILE, b"x")],
            &[("top/..", DIR, b"")],
            &[("top/link", EntryType::Symlink, b"")],
            &[("top/link", EntryType::Link, b"")],
            &[("top/fifo", EntryType::Fifo, b"")],
            &[("loose-file", FILE, b"x")],
            &[("top/a", FILE, b"x"), ("other/b", FILE, b"x")],
            &[("top/a", FILE, b"x"), ("top/a", FILE, b"y")],
        ];
        for entries in cases {
            let root = tempfile::tempdir().unwrap();
            let models = root.path().join("models");
            std::fs::create_dir(&models).unwrap();
            let result = install(&SENSEVOICE, &tar_bz2(entries)[..], &models);
            assert!(result.is_err(), "{entries:?}");
            assert_eq!(names(&models), [""; 0], "{entries:?}");
            assert_eq!(names(root.path()), ["models"], "{entries:?}");
        }
        assert!(!Path::new("/tmp/rwasr-evil").exists());
    }

    #[test]
    fn failed_updates_keep_the_installed_model() {
        let models = tempfile::tempdir().unwrap();
        install(&SENSEVOICE, &good()[..], models.path()).unwrap();
        let archive = good();
        let mut damaged = archive.clone();
        let end = damaged.len() - 5;
        damaged[end] ^= 0xff;
        let incomplete = tar_bz2(&[("top/tokens.txt", FILE, b"new")]);
        for bad in [
            &archive[..archive.len() / 2],
            &archive[..archive.len() - 4],
            &damaged,
            &incomplete,
            b"<html>not an archive</html>",
        ] {
            assert!(install(&SENSEVOICE, bad, models.path()).is_err());
            let tokens = SENSEVOICE.dir(models.path()).join("tokens.txt");
            assert_eq!(std::fs::read(tokens).unwrap(), b"tokens");
            assert_eq!(names(models.path()), ["sensevoice-small"]);
        }
    }

    #[test]
    fn leftovers_of_dead_downloads_are_removed() {
        let models = tempfile::tempdir().unwrap();
        // Above the largest macOS process id.
        let dead = models.path().join(".sensevoice-small.4000000.part");
        let running = models.path().join(".sensevoice-small.1.part");
        for dir in [&dead, &running] {
            std::fs::create_dir(dir).unwrap();
            File::create(dir.join("x"))
                .unwrap()
                .write_all(b"x")
                .unwrap();
        }
        install(&SENSEVOICE, &good()[..], models.path()).unwrap();
        assert!(!dead.exists());
        assert!(running.exists());
    }

    #[test]
    fn mirrors_prefix_the_official_url() {
        let direct = url_through(None, &SENSEVOICE).unwrap();
        assert_eq!(
            direct,
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2024-07-17.tar.bz2"
        );
        assert_eq!(
            url_through(Some("https://mirror.example/"), &SENSEVOICE).unwrap(),
            format!("https://mirror.example/{direct}")
        );
        assert!(url_through(Some("mirror.example"), &SENSEVOICE).is_err());
    }
}

use crate::catalog::{self, PACKS, PHASE_2, Pack, SUPPORT_FILES};
use crate::cli::ModelCommand;
use crate::config::{Config, ConfigFile, EngineKind};
use crate::paths;
use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::blocking::Client;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

const REPOSITORY: &str = "TelegramMessenger/TinyASR/resolve/main/models";

pub fn run(command: ModelCommand) -> Result<()> {
    match command {
        ModelCommand::List => list(),
        ModelCommand::Pull { name, force } => pull(known(&name)?, force),
        ModelCommand::Use { name } => activate(known(&name)?),
        ModelCommand::Rm { name } => remove(known(&name)?),
        ModelCommand::Dir => {
            println!("{}", paths::models_dir().display());
            Ok(())
        }
    }
}

fn known(name: &str) -> Result<&'static Pack> {
    if PHASE_2.contains(&name) {
        bail!("`{name}`: Phase 2 engine — coming next");
    }
    if let Some(pack) = catalog::find(name) {
        return Ok(pack);
    }
    let covering: Vec<_> = PACKS
        .iter()
        .filter(|p| p.has_lang(name))
        .map(|p| p.id)
        .collect();
    if covering.is_empty() {
        bail!("unknown model `{name}` (see `rwasr model list`)");
    }
    bail!(
        "unknown model `{name}`; it is covered by: {}",
        covering.join(", ")
    );
}

fn list() -> Result<()> {
    let dir = paths::models_dir();
    let config = Config::load()?;
    let active = (config.asr.engine == EngineKind::TinyAsr).then_some(&*config.asr.tinyasr.model);
    println!(
        "  {:<20} {:<10} {:>9}  STATUS",
        "MODEL", "ENGINE", "DOWNLOAD"
    );
    for pack in PACKS {
        let mark = if active == Some(pack.id) { '*' } else { ' ' };
        let status = if pack.installed(&dir) {
            "installed"
        } else {
            "-"
        };
        println!(
            "{mark} {:<20} {:<10} {:>6} MB  {status}",
            pack.id, "tinyasr", pack.mb
        );
    }
    for (id, engine) in PHASE_2.iter().zip(["sensevoice", "qwen3-asr"]) {
        println!("  {id:<20} {engine:<10} {:>9}  Phase 2 (coming next)", "-");
    }
    println!("\n* = selected. Model names are the languages they cover.");
    Ok(())
}

pub fn pull(pack: &Pack, force: bool) -> Result<()> {
    let dir = paths::models_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let endpoint = std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| "https://huggingface.co".into());
    let base = format!("{}/{REPOSITORY}", endpoint.trim().trim_end_matches('/'));
    // The default total timeout would abort large downloads on slow links.
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(None)
        .build()?;
    let pack_file = pack.file();
    for file in SUPPORT_FILES.into_iter().chain([&*pack_file]) {
        let target = dir.join(file);
        if target.is_file() && !force {
            eprintln!("{file}: already installed");
            continue;
        }
        fetch(&client, &format!("{base}/{file}.gz"), &target)
            .with_context(|| format!("downloading {file}"))?;
    }
    eprintln!("`{}` is ready in {}", pack.id, dir.display());
    Ok(())
}

/// Downloads and decompresses to a temporary file, then renames it into place. The gzip checksum
/// catches truncated or damaged downloads.
fn fetch(client: &Client, url: &str, target: &Path) -> Result<()> {
    let response = client.get(url).send()?.error_for_status()?;
    let bar = match response.content_length() {
        Some(length) => ProgressBar::new(length).with_style(ProgressStyle::with_template(
            "{msg:<22} {bar:30} {bytes:>10}/{total_bytes} {bytes_per_sec:>12} eta {eta}",
        )?),
        None => ProgressBar::new_spinner(),
    };
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    bar.set_message(name.clone().into_owned());

    let partial = target.with_file_name(format!("{name}.{}.part", std::process::id()));
    let unpacked = unpack(bar.wrap_read(response), &partial)
        .and_then(|()| Ok(std::fs::rename(&partial, target)?));
    if unpacked.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    bar.finish();
    unpacked
}

fn unpack(compressed: impl Read, target: &Path) -> Result<()> {
    let mut file = File::create(target)?;
    let size = std::io::copy(&mut GzDecoder::new(compressed), &mut file)?;
    if size == 0 {
        bail!("the server sent an empty file");
    }
    file.sync_all()?;
    Ok(())
}

pub fn activate(pack: &Pack) -> Result<()> {
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    file.set("asr.engine", EngineKind::TinyAsr.name())?;
    file.set("asr.tinyasr.model", pack.id)?;
    file.save(&path)?;
    eprintln!("using `{}`", pack.id);
    if !pack.installed(&paths::models_dir()) {
        eprintln!(
            "it is not installed yet: run `rwasr model pull {}`",
            pack.id
        );
    }
    Ok(())
}

fn remove(pack: &Pack) -> Result<()> {
    let path = paths::models_dir().join(pack.file());
    match std::fs::remove_file(&path) {
        Ok(()) => eprintln!("removed {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("`{}` is not installed", pack.id)
        }
        Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
    }
    if Config::load()?.asr.tinyasr.model == pack.id {
        eprintln!("note: it is still the configured model; pick another with `rwasr model use`");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = GzEncoder::new(Vec::new(), Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    #[test]
    fn unpacks_and_rejects_damage() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("m");
        let packed = gz(b"model bytes");
        unpack(&packed[..], &out).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"model bytes");
        assert!(unpack(&packed[..packed.len() - 6], &out).is_err());
        let mut flipped = packed.clone();
        let crc = flipped.len() - 8;
        flipped[crc] ^= 1;
        assert!(unpack(&flipped[..], &out).is_err());
        assert!(unpack(&gz(b"")[..], &out).is_err());
    }

    #[test]
    fn model_names_are_checked() {
        let error = |name| known(name).unwrap_err().to_string();
        assert!(known("zh").is_ok());
        assert!(error("sensevoice-small").contains("Phase 2"));
        assert!(error("qwen3-asr-0.6b").contains("Phase 2"));
        assert!(error("en").contains("en-es-it-pt"));
        assert!(error("../x").contains("unknown model"));
    }
}

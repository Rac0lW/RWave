use super::{print_next, restart_step};
use crate::asr;
use crate::catalog::{Bundle, Model, PACKS, Pack, SUPPORT_FILES};
use crate::cli::ModelCommand;
use crate::config::{Config, ConfigFile};
use crate::paths;
use crate::theme::Theme;
use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::blocking::{Client, Response};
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

fn known(name: &str) -> Result<Model> {
    if let Some(model) = Model::find(name) {
        return Ok(model);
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
    let theme = Theme::stdout();
    println!(
        "{}",
        theme.muted(format!(
            "  {:<20} {:<10} {:>9}  STATUS",
            "MODEL", "ENGINE", "DOWNLOAD"
        ))
    );
    for model in Model::all() {
        let selected = model.is_selected(&config.asr);
        let installed = model.installed(&dir);
        let status = match (installed, asr::built_in(model.engine())) {
            (true, true) => theme.ok("installed"),
            (true, false) => theme.warn("installed, but this build lacks the engine"),
            (false, true) => theme.muted("-"),
            (false, false) => theme.muted("needs a build with the `sherpa` feature"),
        };
        let id = match (selected, installed) {
            (true, _) => theme.focus(model.id()),
            (false, true) => theme.primary(model.id()),
            (false, false) => theme.muted(model.id()),
        };
        println!(
            "{} {id:<20} {:<10} {:>6} {}  {status}",
            theme.focus(if selected { '*' } else { ' ' }),
            theme.muted(model.engine().name()),
            theme.secondary(model.mb()),
            theme.secondary("MB"),
        );
    }
    let legend = "* = selected. TinyASR model names are the languages they cover.";
    println!("\n{}", theme.secondary(legend));
    Ok(())
}

pub fn pull(model: Model, force: bool) -> Result<()> {
    asr::require_built_in(model.engine())?;
    let dir = paths::models_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    // The default total timeout would abort large downloads on slow links.
    let client = Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(None)
        .build()?;
    match model {
        Model::Pack(pack) => pull_pack(&client, pack, &dir, force)?,
        Model::Bundle(bundle) => pull_bundle(&client, bundle, &dir, force)?,
    }
    eprintln!("`{}` is ready in {}", model.id(), dir.display());
    Ok(())
}

#[cfg(feature = "sherpa")]
fn pull_bundle(client: &Client, bundle: &Bundle, dir: &Path, force: bool) -> Result<()> {
    if bundle.installed(dir) && !force {
        eprintln!("{}: already installed", bundle.id);
        return Ok(());
    }
    let url = crate::bundle::url(bundle)?;
    let (response, bar) = open(client, &url, bundle.id)?;
    let installed = crate::bundle::install(bundle, bar.wrap_read(response), dir);
    bar.finish();
    installed.with_context(|| format!("installing {} from {url}", bundle.id))
}

#[cfg(not(feature = "sherpa"))]
fn pull_bundle(_: &Client, bundle: &Bundle, _: &Path, _: bool) -> Result<()> {
    asr::require_built_in(bundle.engine)
}

fn pull_pack(client: &Client, pack: &Pack, dir: &Path, force: bool) -> Result<()> {
    let endpoint = std::env::var("HF_ENDPOINT")
        .ok()
        .filter(|e| !e.trim().is_empty())
        .unwrap_or_else(|| "https://huggingface.co".into());
    let base = format!("{}/{REPOSITORY}", endpoint.trim().trim_end_matches('/'));
    let pack_file = pack.file();
    for file in SUPPORT_FILES.into_iter().chain([&*pack_file]) {
        let target = dir.join(file);
        if target.is_file() && !force {
            eprintln!("{file}: already installed");
            continue;
        }
        fetch(client, &format!("{base}/{file}.gz"), &target)
            .with_context(|| format!("downloading {file}"))?;
    }
    Ok(())
}

/// Starts a download and its progress bar.
fn open(client: &Client, url: &str, name: &str) -> Result<(Response, ProgressBar)> {
    let response = client.get(url).send()?.error_for_status()?;
    let bar = match response.content_length() {
        Some(length) => ProgressBar::new(length).with_style(ProgressStyle::with_template(
            "{msg:<22} {bar:30} {bytes:>10}/{total_bytes} {bytes_per_sec:>12} eta {eta}",
        )?),
        None => ProgressBar::new_spinner(),
    };
    bar.set_message(name.to_owned());
    Ok((response, bar))
}

/// Downloads and decompresses to a temporary file, then renames it into place. The gzip checksum
/// catches truncated or damaged downloads.
fn fetch(client: &Client, url: &str, target: &Path) -> Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let (response, bar) = open(client, url, &name)?;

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

fn activate(model: Model) -> Result<()> {
    asr::require_built_in(model.engine())?;
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    file.set("asr.engine", model.engine().name())?;
    if let Model::Pack(pack) = model {
        file.set("asr.tinyasr.model", pack.id)?;
    }
    file.save(&path)?;
    let id = model.id();
    eprintln!("using `{id}`");
    let mut next = Vec::new();
    if !model.installed(&paths::models_dir()) {
        next.push((format!("rwasr model pull {id}"), "download the model"));
    }
    next.extend(restart_step());
    print_next(&next);
    Ok(())
}

fn remove(model: Model) -> Result<()> {
    let dir = paths::models_dir();
    let (path, removed) = match model {
        Model::Pack(pack) => {
            let path = dir.join(pack.file());
            let removed = std::fs::remove_file(&path);
            (path, removed)
        }
        Model::Bundle(bundle) => {
            let path = bundle.dir(&dir);
            let removed = std::fs::remove_dir_all(&path);
            (path, removed)
        }
    };
    match removed {
        Ok(()) => eprintln!("removed {}", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            bail!("`{}` is not installed", model.id())
        }
        Err(e) => return Err(e).with_context(|| format!("removing {}", path.display())),
    }
    if model.is_selected(&Config::load()?.asr) {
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
        assert_eq!(
            known("sensevoice-small").unwrap().engine().name(),
            "sensevoice"
        );
        assert_eq!(
            known("qwen3-asr-0.6b").unwrap().engine().name(),
            "qwen3-asr"
        );
        assert!(error("en").contains("en-es-it-pt"));
        assert!(error("../x").contains("unknown model"));
    }
}

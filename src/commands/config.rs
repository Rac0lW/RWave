use crate::cli::ConfigCommand;
use crate::config::{Config, ConfigFile, SECRET_KEYS, mask};
use crate::theme::{self, Theme};
use crate::{paths, secrets};
use anyhow::{Context, Result, bail};
use std::io::{IsTerminal, Read};
use std::process::Command;

pub fn run(command: ConfigCommand) -> Result<()> {
    let path = paths::config_file();
    match command {
        ConfigCommand::Show => show(&Config::load()?),
        ConfigCommand::Get { key } => match Config::load()?.get(&key)? {
            Some(toml::Value::String(s)) if SECRET_KEYS.contains(&&*key) => {
                println!("{}", mask(&s));
                Ok(())
            }
            Some(toml::Value::String(s)) => {
                println!("{s}");
                Ok(())
            }
            Some(section @ toml::Value::Table(_)) => {
                let mut section = section;
                mask_secrets(&key, &mut section);
                print!("{}", toml::to_string_pretty(&section)?);
                Ok(())
            }
            Some(value) => {
                println!("{value}");
                Ok(())
            }
            None => bail!("`{key}` is not set in the config file"),
        },
        ConfigCommand::Set {
            keychain,
            key,
            value,
        } => {
            let is_secret = SECRET_KEYS.contains(&&*key);
            if keychain && !is_secret {
                bail!(
                    "only API keys go to the Keychain: {}",
                    SECRET_KEYS.join(", ")
                );
            }
            let value = match value {
                Some(value) => value,
                None if is_secret => read_secret(&key)?,
                None => bail!("missing value for `{key}`"),
            };
            if keychain {
                secrets::keychain_set(&key, &value)?;
                eprintln!("stored `{key}` in the macOS Keychain");
                return Ok(());
            }
            let mut file = ConfigFile::open(&path)?;
            file.set(&key, &value)?;
            file.save(&path)?;
            eprintln!("updated {}", path.display());
            Ok(())
        }
        ConfigCommand::Unset { keychain, key } => {
            if keychain {
                if !SECRET_KEYS.contains(&&*key) {
                    bail!(
                        "only API keys are kept in the Keychain: {}",
                        SECRET_KEYS.join(", ")
                    );
                }
                let existed = secrets::keychain_delete(&key)?;
                eprintln!(
                    "{}",
                    if existed {
                        "removed"
                    } else {
                        "nothing to remove"
                    }
                );
                return Ok(());
            }
            let mut file = ConfigFile::open(&path)?;
            if file.unset(&key)? {
                file.save(&path)?;
                eprintln!("updated {}", path.display());
            } else {
                eprintln!("`{key}` was not set");
            }
            Ok(())
        }
        ConfigCommand::Edit => edit(),
        ConfigCommand::Path => {
            println!("{}", path.display());
            Ok(())
        }
        ConfigCommand::Reset { yes } => reset(yes),
    }
}

fn show(config: &Config) -> Result<()> {
    let theme = Theme::stdout();
    println!(
        "{}",
        theme.secondary(format!("# {}", paths::config_file().display()))
    );
    for (spec, configured) in [
        (&secrets::CLOUD_ASR, &config.asr.cloud.api_key),
        (&secrets::POLISH, &config.polish.api_key),
    ] {
        let used = match secrets::resolve(spec, configured.as_ref()) {
            Some((key, source)) => format!("{} from {source}", mask(&key.0)),
            None => "none".into(),
        };
        println!(
            "{}",
            theme.secondary(format!("# {} in use: {used}", spec.key))
        );
    }
    let toml = if theme.enabled {
        config.to_highlighted_toml(theme)?
    } else {
        config.to_masked_toml()?
    };
    print!("\n{toml}");
    Ok(())
}

fn mask_secrets(prefix: &str, section: &mut toml::Value) {
    for secret in SECRET_KEYS {
        let Some(rest) = secret
            .strip_prefix(prefix)
            .and_then(|r| r.strip_prefix('.'))
        else {
            continue;
        };
        let leaf = rest
            .split('.')
            .try_fold(&mut *section, |value, part| value.get_mut(part));
        if let Some(toml::Value::String(s)) = leaf {
            *s = mask(s);
        }
    }
}

fn read_secret(key: &str) -> Result<String> {
    if std::io::stdin().is_terminal() {
        return Ok(dialoguer::Password::with_theme(&theme::prompts())
            .with_prompt(key)
            .interact()?);
    }
    let mut value = String::new();
    std::io::stdin().read_to_string(&mut value)?;
    Ok(value.trim().to_owned())
}

fn edit() -> Result<()> {
    let path = paths::config_file();
    if !path.exists() {
        paths::write_atomic(
            &path,
            toml::to_string_pretty(&Config::default())?.as_bytes(),
        )?;
    }
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "vi".into());
    // The variable may hold arguments (`code --wait`), so a shell has to split it.
    let status = Command::new("/bin/sh")
        .args(["-c", &format!("{editor} \"$1\""), "sh"])
        .arg(&path)
        .status()
        .with_context(|| format!("starting `{editor}`"))?;
    if !status.success() {
        bail!("`{editor}` failed: {status}");
    }
    ConfigFile::open(&path)?;
    Ok(())
}

fn reset(yes: bool) -> Result<()> {
    let path = paths::config_file();
    if !path.exists() {
        eprintln!("already at defaults");
        return Ok(());
    }
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("pass --yes to reset without a terminal");
        }
        let confirmed = dialoguer::Confirm::with_theme(&theme::prompts())
            .with_prompt(format!("Reset {} to defaults?", path.display()))
            .default(false)
            .interact()?;
        if !confirmed {
            return Ok(());
        }
    }
    let backup = path.with_extension("toml.bak");
    paths::write_atomic(&backup, &std::fs::read(&path)?)?;
    paths::write_atomic(&path, b"")?;
    eprintln!("reset; the old file is {}", backup.display());
    Ok(())
}

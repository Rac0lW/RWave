//! Asks where an API key comes from, for the setup of an OpenAI-compatible API.
use super::select;
use crate::config::{ConfigFile, Secret, mask};
use crate::providers;
use crate::secrets::{self, SecretSpec, Source};
use crate::theme;
use anyhow::{Result, bail};
use dialoguer::Password;

/// Held back until the answers are saved, so that leaving a wizard changes nothing.
#[must_use]
pub enum KeychainChange {
    Keep,
    Store(Secret),
    Remove,
}

impl KeychainChange {
    pub fn apply(&self, spec: &SecretSpec) -> Result<()> {
        match self {
            Self::Keep => {}
            Self::Store(secret) => {
                secrets::keychain_set(spec.key, &secret.0)?;
                eprintln!("stored `{}` in the macOS Keychain", spec.key);
            }
            Self::Remove => {
                secrets::keychain_delete(spec.key)?;
                if secrets::keychain_get(spec.key).is_some() {
                    bail!("the Keychain still holds `{}`", spec.key);
                }
                eprintln!("removed `{}` from the macOS Keychain", spec.key);
            }
        }
        Ok(())
    }
}

enum Choice {
    Import(Secret),
    EnvOnly,
    EnterForKeychain,
    EnterForFile,
    Keep,
}

/// `file` already has the new URL; `previous_url` is the one that a stored key was meant for.
pub fn ask(file: &mut ConfigFile, spec: &SecretSpec, previous_url: &str) -> Result<KeychainChange> {
    let (url, configured) = (spec.endpoint)(&file.config);
    let existing = secrets::resolve_for_url(spec, url, configured);
    let in_keychain = secrets::keychain_get(spec.key).is_some();
    let host = providers::host(url).unwrap_or_default();
    let same_host = providers::host(previous_url).as_ref() == Some(&host);
    let provider = providers::for_url(url);
    let detected = provider.and_then(|p| Some((p.env, p.key(providers::process_env)?)));

    // A stored key would win over the variable.
    let stored = in_keychain || configured.is_some();
    let removal = if stored {
        "; removes the stored key"
    } else {
        ""
    };
    let keep = match &existing {
        Some((key, source))
            if same_host || provider.is_some_and(|p| *source == Source::Env(p.env)) =>
        {
            format!("Keep existing ({} from {source})", mask(&key.0))
        }
        Some((key, source)) => format!(
            "Keep existing ({} from {source}), and send it to {host}",
            mask(&key.0)
        ),
        None => "Continue without a key".into(),
    };
    let mut default = 0;
    let mut options = Vec::new();
    if let Some((env, key)) = detected {
        options.push((
            format!("Import {env} into macOS Keychain (recommended for background service)"),
            Choice::Import(key),
        ));
        options.push((
            format!("Use {env} only (terminal only{removal})"),
            Choice::EnvOnly,
        ));
        options.push((
            "Enter another key into Keychain".into(),
            Choice::EnterForKeychain,
        ));
    } else {
        let env = provider.map_or(spec.env.to_owned(), |p| {
            format!("{} or {}", p.env, spec.env)
        });
        options.push((
            "Enter a key into macOS Keychain (recommended)".into(),
            Choice::EnterForKeychain,
        ));
        options.push((
            format!("Set {env} yourself (terminal only{removal})"),
            Choice::EnvOnly,
        ));
        if existing.is_some() && same_host {
            default = 3;
        }
    }
    options.push((
        "Store in config file (plain text)".into(),
        Choice::EnterForFile,
    ));
    options.push((keep, Choice::Keep));

    let labels: Vec<_> = options.iter().map(|(label, _)| label).collect();
    let chosen = select("API key", &labels, default)?;
    let remove = if in_keychain {
        KeychainChange::Remove
    } else {
        KeychainChange::Keep
    };
    Ok(match options.swap_remove(chosen).1 {
        Choice::Import(key) => {
            secrets::check(&key.0)?;
            KeychainChange::Store(key)
        }
        Choice::EnterForKeychain => KeychainChange::Store(enter()?),
        Choice::EnterForFile => {
            file.set_string(spec.key, &enter()?.0)?;
            remove
        }
        Choice::EnvOnly => {
            file.unset(spec.key)?;
            remove
        }
        Choice::Keep => KeychainChange::Keep,
    })
}

fn enter() -> Result<Secret> {
    let secret = Password::with_theme(&theme::prompts())
        .with_prompt("API key (not shown)")
        .validate_with(|text: &String| secrets::check(text.trim()).map_err(|e| e.to_string()))
        .interact()?;
    Ok(Secret(secret.trim().to_owned()))
}

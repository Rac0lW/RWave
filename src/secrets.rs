use crate::config::{Config, Secret};
use crate::providers;
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};

const SERVICE: &str = "rwasr";

/// Where a credential may come from: the config key doubles as the Keychain account name.
pub struct SecretSpec {
    pub key: &'static str,
    pub env: &'static str,
    /// The URL this credential is sent to, and its value in the config file.
    pub endpoint: fn(&Config) -> (&str, Option<&Secret>),
}

pub const CLOUD_ASR: SecretSpec = SecretSpec {
    key: "asr.cloud.api_key",
    env: "RWASR_ASR_API_KEY",
    endpoint: |c| (c.asr.cloud.base_url.as_str(), c.asr.cloud.api_key.as_ref()),
};
pub const POLISH: SecretSpec = SecretSpec {
    key: "polish.api_key",
    env: "RWASR_POLISH_API_KEY",
    endpoint: |c| (c.polish.base_url.as_str(), c.polish.api_key.as_ref()),
};

#[derive(Debug, PartialEq, Eq)]
pub enum Source {
    Env(&'static str),
    Keychain,
    ConfigFile,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Env(name) => write!(f, "environment variable {name}"),
            Self::Keychain => f.write_str("macOS Keychain"),
            Self::ConfigFile => f.write_str("config file"),
        }
    }
}

pub fn resolve(spec: &SecretSpec, config: &Config) -> Option<(Secret, Source)> {
    let (base_url, configured) = (spec.endpoint)(config);
    resolve_for_url(spec, base_url, configured)
}

/// The variable of a well-known provider counts only if `base_url` is on that provider's own host.
pub fn resolve_for_url(
    spec: &SecretSpec,
    base_url: &str,
    configured: Option<&Secret>,
) -> Option<(Secret, Source)> {
    resolve_with(
        spec,
        base_url,
        configured,
        providers::process_env,
        keychain_get,
    )
}

fn resolve_with(
    spec: &SecretSpec,
    base_url: &str,
    configured: Option<&Secret>,
    env: impl Fn(&str) -> Option<String>,
    keychain: impl Fn(&str) -> Option<String>,
) -> Option<(Secret, Source)> {
    let usable = |value: String, source| {
        let value = value.trim();
        (!value.is_empty()).then(|| (Secret(value.to_owned()), source))
    };
    env(spec.env)
        .and_then(|value| usable(value, Source::Env(spec.env)))
        .or_else(|| usable(keychain(spec.key)?, Source::Keychain))
        .or_else(|| usable(configured?.0.clone(), Source::ConfigFile))
        .or_else(|| {
            let provider = providers::for_url(base_url)?;
            Some((provider.key(&env)?, Source::Env(provider.env)))
        })
}

pub fn keychain_get(account: &str) -> Option<String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8(out.stdout).ok()?.trim_end().to_owned())
}

/// What the Keychain and an HTTP header can both hold.
pub fn check(secret: &str) -> Result<()> {
    if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("an API key must be non-empty printable ASCII without spaces");
    }
    Ok(())
}

/// Stores through `security -i`, so the secret travels on stdin and never shows up in `ps`.
pub fn keychain_set(account: &str, secret: &str) -> Result<()> {
    check(secret)?;
    let hex: String = secret.bytes().map(|b| format!("{b:02x}")).collect();
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("running /usr/bin/security")?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    writeln!(
        stdin,
        "add-generic-password -U -s {SERVICE} -a {account} -X {hex}"
    )?;
    drop(stdin);
    child.wait()?;
    if keychain_get(account).as_deref() != Some(secret) {
        bail!("the Keychain did not accept the value for `{account}` (is it locked?)");
    }
    Ok(())
}

/// Returns whether an entry existed.
pub fn keychain_delete(account: &str) -> Result<bool> {
    let status = Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", SERVICE, "-a", account])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("running /usr/bin/security")?;
    Ok(status.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::PROVIDERS;

    const OPENAI: &str = "https://api.openai.com/v1";

    fn pick(
        base_url: &str,
        env: &[(&str, &str)],
        keychain: Option<&str>,
        file: Option<&str>,
    ) -> Option<(String, Source)> {
        resolve_with(
            &POLISH,
            base_url,
            file.map(|s| Secret(s.into())).as_ref(),
            |name| {
                env.iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.to_string())
            },
            |_| keychain.map(Into::into),
        )
        .map(|(s, source)| (s.0, source))
    }

    #[test]
    fn precedence_is_specific_env_then_keychain_then_file_then_provider_env() {
        let env = [
            ("OPENAI_API_KEY", "general"),
            ("RWASR_POLISH_API_KEY", "own"),
        ];
        assert_eq!(
            pick(OPENAI, &env, Some("kc"), Some("file")),
            Some(("own".into(), Source::Env("RWASR_POLISH_API_KEY")))
        );
        assert_eq!(
            pick(OPENAI, &env[..1], Some("kc"), Some("file")),
            Some(("kc".into(), Source::Keychain))
        );
        assert_eq!(
            pick(OPENAI, &env[..1], None, Some("file")),
            Some(("file".into(), Source::ConfigFile))
        );
        assert_eq!(
            pick(OPENAI, &env[..1], None, None),
            Some(("general".into(), Source::Env("OPENAI_API_KEY")))
        );
        assert_eq!(pick(OPENAI, &[], None, None), None);
    }

    #[test]
    fn blank_values_are_skipped() {
        let env = [("RWASR_POLISH_API_KEY", " "), ("OPENAI_API_KEY", " ")];
        assert_eq!(
            pick(OPENAI, &env, Some(""), Some("file\n")),
            Some(("file".into(), Source::ConfigFile))
        );
        assert_eq!(pick(OPENAI, &env, None, None), None);
    }

    #[test]
    fn provider_keys_go_only_to_their_own_host() {
        let every_key: Vec<_> = PROVIDERS.iter().map(|p| (p.env, p.id)).collect();
        for provider in &PROVIDERS {
            assert_eq!(
                pick(provider.base_url, &every_key, None, None),
                Some((provider.id.into(), Source::Env(provider.env)))
            );
            let others: Vec<_> = every_key
                .iter()
                .copied()
                .filter(|(env, _)| *env != provider.env)
                .collect();
            assert_eq!(pick(provider.base_url, &others, None, None), None);
        }
        for url in ["https://proxy.example/v1", "http://localhost:11434/v1"] {
            assert_eq!(pick(url, &every_key, None, None), None, "{url}");
            assert_eq!(
                pick(url, &every_key, Some("kc"), None),
                Some(("kc".into(), Source::Keychain))
            );
        }
    }
}

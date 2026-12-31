use crate::config::Secret;
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};

const SERVICE: &str = "rwasr";

/// Where a credential may come from: the config key doubles as the Keychain account name.
pub struct SecretSpec {
    pub key: &'static str,
    pub env: &'static str,
    pub fallback_env: &'static str,
}

pub const CLOUD_ASR: SecretSpec = SecretSpec {
    key: "asr.cloud.api_key",
    env: "RWASR_ASR_API_KEY",
    fallback_env: "OPENAI_API_KEY",
};
pub const POLISH: SecretSpec = SecretSpec {
    key: "polish.api_key",
    env: "RWASR_POLISH_API_KEY",
    fallback_env: "OPENAI_API_KEY",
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

pub fn resolve(spec: &SecretSpec, configured: Option<&Secret>) -> Option<(Secret, Source)> {
    resolve_with(
        spec,
        configured,
        |name| std::env::var(name).ok(),
        keychain_get,
    )
}

fn resolve_with(
    spec: &SecretSpec,
    configured: Option<&Secret>,
    env: impl Fn(&str) -> Option<String>,
    keychain: impl Fn(&str) -> Option<String>,
) -> Option<(Secret, Source)> {
    let from_specific_env =
        std::iter::once_with(|| Some((env(spec.env)?, Source::Env(spec.env)))).flatten();
    let from_keychain =
        std::iter::once_with(|| Some((keychain(spec.key)?, Source::Keychain))).flatten();
    let from_config = configured.map(|s| (s.0.clone(), Source::ConfigFile));
    let from_fallback_env = std::iter::once_with(|| {
        Some((env(spec.fallback_env)?, Source::Env(spec.fallback_env)))
    })
    .flatten();
    from_specific_env
        .chain(from_keychain)
        .chain(from_config)
        .chain(from_fallback_env)
        .map(|(value, source)| (value.trim().to_owned(), source))
        .find(|(value, _)| !value.is_empty())
        .map(|(value, source)| (Secret(value), source))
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

/// Stores through `security -i`, so the secret travels on stdin and never shows up in `ps`.
pub fn keychain_set(account: &str, secret: &str) -> Result<()> {
    if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        bail!("an API key must be non-empty printable ASCII without spaces");
    }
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

    fn pick(
        env: &[(&str, &str)],
        keychain: Option<&str>,
        file: Option<&str>,
    ) -> Option<(String, Source)> {
        resolve_with(
            &POLISH,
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
    fn precedence_is_specific_env_then_keychain_then_file_then_fallback_env() {
        let env = [
            ("OPENAI_API_KEY", "general"),
            ("RWASR_POLISH_API_KEY", "own"),
        ];
        assert_eq!(
            pick(&env, Some("kc"), Some("file")),
            Some(("own".into(), Source::Env("RWASR_POLISH_API_KEY")))
        );
        assert_eq!(
            pick(&env[..1], Some("kc"), Some("file")),
            Some(("kc".into(), Source::Keychain))
        );
        assert_eq!(
            pick(&env[..1], None, Some("file")),
            Some(("file".into(), Source::ConfigFile))
        );
        assert_eq!(
            pick(&env[..1], None, None),
            Some(("general".into(), Source::Env("OPENAI_API_KEY")))
        );
        assert_eq!(pick(&[], None, None), None);
    }

    #[test]
    fn blank_values_are_skipped() {
        assert_eq!(
            pick(&[("OPENAI_API_KEY", " ")], None, Some("file\n")),
            Some(("file".into(), Source::ConfigFile))
        );
    }
}

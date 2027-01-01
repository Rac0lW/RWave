use super::api_key::{self, KeychainChange};
use super::{input, print_next, restart_step, select};
use crate::cli::PolishCommand;
use crate::config::{Config, ConfigFile, PolishConfig, mask};
use crate::paths;
use crate::providers::{self, PROVIDERS, Provider};
use crate::secrets::{self, POLISH, Source};
use crate::theme::{NextStep, Theme};
use anyhow::{Result, bail};
use std::io::IsTerminal;

const PRESETS: [(&str, &str); 4] = [
    ("clean", "fix punctuation and errors, drop filler words"),
    ("code", "the same, with identifiers and commands as in code"),
    ("concise", "rewrite as short, clear sentences"),
    ("translate-en", "translate into English"),
];
const PROMPT_WINS: &str = "polish.system_prompt is set and replaces the style";

pub fn run(command: PolishCommand) -> Result<()> {
    match command {
        PolishCommand::Status => status(&Config::load()?),
        PolishCommand::Setup => setup(),
        PolishCommand::On => switch(true),
        PolishCommand::Off => switch(false),
    }
}

pub fn setup_step(about: &'static str) -> NextStep {
    ("rwasr polish setup".into(), about)
}

/// Whether requests would fail for want of a key.
pub fn lacks_key(config: &Config) -> bool {
    !providers::is_local(&config.polish.base_url) && secrets::resolve(&POLISH, config).is_none()
}

fn status(config: &Config) -> Result<()> {
    let theme = Theme::stdout();
    let polish = &config.polish;
    let row = |name: &str, value: String| println!("{:<10} {value}", theme.secondary(name));
    row(
        "polish:",
        if polish.enabled {
            theme.focus("on").to_string()
        } else {
            theme.muted("off").to_string()
        },
    );
    let provider = providers::for_url(&polish.base_url).map_or("custom", |p| p.name);
    row("provider:", theme.primary(provider).to_string());
    row("base_url:", theme.primary(&polish.base_url).to_string());
    row("model:", theme.primary(&polish.model).to_string());
    let preset = config.get("polish.preset")?;
    let preset = preset.as_ref().and_then(|v| v.as_str()).unwrap_or_default();
    row("preset:", theme.primary(preset).to_string());
    if has_custom_prompt(polish) {
        row("", theme.warn(PROMPT_WINS).to_string());
    }
    let key = secrets::resolve(&POLISH, config);
    row(
        "api key:",
        match &key {
            Some((key, source)) => format!("{} from {source}", theme.primary(mask(&key.0))),
            None => theme.muted("none").to_string(),
        },
    );
    if let Some((_, Source::Env(_))) = key {
        row(
            "",
            theme
                .secondary("the background service does not see this variable")
                .to_string(),
        );
    }

    let detected = providers::detect_in_env();
    if !detected.is_empty() {
        println!("\n{}", theme.secondary("Provider keys in this shell"));
        for found in &detected {
            println!(
                "  {:<18} {:<20} {}",
                theme.primary(found.provider.name),
                theme.secondary(found.provider.env),
                theme.muted(&found.preview)
            );
        }
    }
    let next = if polish.enabled && lacks_key(config) {
        Some(setup_step("polish is on, but has no API key"))
    } else if !polish.enabled && !detected.is_empty() {
        Some(setup_step("use one of these keys for polish"))
    } else if !detected.is_empty() {
        Some(setup_step("change the provider, key or style"))
    } else {
        None
    };
    print!("{}", theme.checklist("Next", next.as_slice()));
    Ok(())
}

fn has_custom_prompt(config: &PolishConfig) -> bool {
    let prompt = config.system_prompt.as_deref();
    prompt.is_some_and(|p| !p.trim().is_empty())
}

fn switch(on: bool) -> Result<()> {
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    let state = if on { "on" } else { "off" };
    let changed = file.config.polish.enabled != on;
    if changed {
        file.set("polish.enabled", &on.to_string())?;
        file.save(&path)?;
        eprintln!("polish is now {state}");
    } else {
        eprintln!("polish is already {state}");
    }
    let mut next = Vec::new();
    if on && lacks_key(&file.config) {
        next.push(setup_step("no API key yet: choose a provider and key"));
    }
    if changed {
        next.extend(restart_step());
    }
    print_next(&next);
    Ok(())
}

fn setup() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwasr polish setup` needs a terminal; use `rwasr config set` in scripts");
    }
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    let theme = Theme::stderr();
    eprintln!(
        "{}  {}",
        theme.focus("LLM polish setup"),
        theme.secondary("nothing is saved before the last question")
    );
    let keychain = ask(&mut file, |current, total, title| {
        eprintln!("\n{}", theme.step_header(current, total, title, ""));
    })?;
    keychain.apply(&POLISH)?;
    file.save(&path)?;
    eprintln!("\npolish is on; saved {}", path.display());
    let mut next: Vec<_> = restart_step().into_iter().collect();
    next.push((
        "rwasr doctor --check-api".into(),
        "test the provider and the key",
    ));
    print_next(&next);
    Ok(())
}

/// Asks for everything polish needs and turns it on in `file`. `header` announces each of the
/// three parts with its number, their count and its title.
pub fn ask(file: &mut ConfigFile, header: impl Fn(usize, usize, &str)) -> Result<KeychainChange> {
    header(1, 3, "Provider");
    let previous_url = file.config.polish.base_url.clone();
    choose_provider(file)?;
    header(2, 3, "API key");
    let keychain = api_key::ask(file, &POLISH, &previous_url)?;
    header(3, 3, "Polish style");
    let labels = PRESETS.map(|(name, about)| format!("{name}: {about}"));
    let chosen = select("Style", &labels, file.config.polish.preset as usize)?;
    file.set("polish.preset", PRESETS[chosen].0)?;
    if has_custom_prompt(&file.config.polish) {
        eprintln!("{}", Theme::stderr().warn(PROMPT_WINS));
    }
    file.set("polish.enabled", "true")?;
    Ok(keychain)
}

fn choose_provider(file: &mut ConfigFile) -> Result<()> {
    let detected = providers::detect_in_env();
    let hint = |provider: &Provider| {
        let found = detected.iter().find(|d| d.provider == provider);
        found.map(|d| format!("{} (detected: {d})", provider.name))
    };
    // A stable sort: detected providers first, otherwise in the order of the table.
    let mut listed: Vec<&Provider> = PROVIDERS.iter().collect();
    listed.sort_by_key(|p| hint(p).is_none());
    let mut labels: Vec<_> = listed
        .iter()
        .map(|p| hint(p).unwrap_or_else(|| p.name.into()))
        .collect();
    labels.push("Custom OpenAI-compatible API".into());

    let polish = &file.config.polish;
    let current = providers::for_url(&polish.base_url);
    let untouched = !polish.enabled && polish.base_url == PolishConfig::default().base_url;
    let default = if untouched && !detected.is_empty() {
        0
    } else {
        let position = listed.iter().position(|p| Some(*p) == current);
        position.unwrap_or(listed.len())
    };
    let chosen = listed.get(select("Provider", &labels, default)?).copied();
    let (base_url, model) = match chosen {
        // Choosing the same one again keeps what was customized.
        _ if chosen == current => (polish.base_url.clone(), polish.model.clone()),
        Some(provider) => (provider.base_url.into(), provider.model.into()),
        None => (String::new(), String::new()),
    };
    ask_endpoint(file, "polish", &base_url, &model)
}

pub fn ask_endpoint(
    file: &mut ConfigFile,
    section: &str,
    base_url: &str,
    model: &str,
) -> Result<()> {
    let url = input("base_url", base_url, |text| {
        if providers::host(text).is_none() {
            bail!("not an http:// or https:// URL");
        }
        Ok(())
    })?;
    file.set_string(&format!("{section}.base_url"), &url)?;
    let model = input("model", model, |_| Ok(()))?;
    file.set_string(&format!("{section}.model"), &model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_listed_in_the_order_of_the_presets() {
        for (i, (name, _)) in PRESETS.into_iter().enumerate() {
            let mut file = ConfigFile::parse("").unwrap();
            file.set("polish.preset", name).unwrap();
            assert_eq!(file.config.polish.preset as usize, i, "{name}");
        }
    }
}

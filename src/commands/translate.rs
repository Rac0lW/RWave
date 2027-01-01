use super::api_key::{self, KeychainChange};
use super::{input, polish, print_next, restart_step, select};
use crate::cli::TranslateCommand;
use crate::config::{Config, ConfigFile, TranslateConfig, TranslateKey, mask};
use crate::paths;
use crate::secrets::{self, POLISH, Source};
use crate::theme::{NextStep, Theme};
use anyhow::{Result, bail};
use std::io::IsTerminal;

/// The value of `translate.target_language` and its label. Any other language is a custom one.
const LANGUAGES: [(&str, &str); 4] = [
    ("English", "English"),
    ("auto", "Auto (Chinese <-> English)"),
    ("Chinese", "Chinese"),
    ("Japanese", "Japanese"),
];

const KEYS: [(TranslateKey, &str, &str); 7] = [
    (
        TranslateKey::RightShift,
        "right_shift",
        "Right Shift (recommended)",
    ),
    (TranslateKey::LeftShift, "left_shift", "Left Shift"),
    (TranslateKey::AnyShift, "any_shift", "Either Shift"),
    (TranslateKey::RightCommand, "right_command", "Right Command"),
    (TranslateKey::LeftCommand, "left_command", "Left Command"),
    (TranslateKey::Control, "control", "Control"),
    (TranslateKey::OtherOption, "other_option", "Other Option"),
];

pub const NO_OTHER_OPTION: &str = "translate.key `other_option` cannot work, because hotkey.key `any_option` records with both Option keys";
const PROMPT_WINS: &str = "translate.system_prompt is set and replaces the target language";

pub fn run(command: TranslateCommand) -> Result<()> {
    match command {
        TranslateCommand::Status => status(&Config::load()?),
        TranslateCommand::Setup => setup(),
        TranslateCommand::On => polish::switch("translate", true, setup_step(polish::NO_KEY)),
        TranslateCommand::Off => polish::switch("translate", false, setup_step(polish::NO_KEY)),
    }
}

pub fn setup_step(about: &'static str) -> NextStep {
    ("rwave translate setup".into(), about)
}

/// How to translate while recording, if the key works.
pub fn usage(config: &Config) -> Option<String> {
    let key = config.translate_key()?.name();
    let translate = &config.translate;
    let goal = if translate.custom_prompt().is_some() {
        String::new()
    } else if translate.is_auto() {
        " between Chinese and English".into()
    } else {
        format!(" to {}", translate.target_language)
    };
    Some(format!("tap {key} while recording to translate{goal}"))
}

/// Tells the user that translation of the current recording was switched. The sound for it is
/// `Recording::play_translate_cue`.
pub fn announce(on: bool, config: &TranslateConfig) {
    if on {
        eprintln!("translate: on ({})", config.direction());
    } else {
        eprintln!("translate: off");
    }
}

fn status(config: &Config) -> Result<()> {
    let theme = Theme::stdout();
    let translate = &config.translate;
    polish::row("translate:", polish::on_or_off(translate.enabled));
    polish::row("hotkey:", theme.primary(translate.key.name()));
    let conflict = translate.key.conflicts_with(config.hotkey.key);
    if conflict {
        polish::row("", theme.warn(NO_OTHER_OPTION));
    }
    let language = if translate.is_auto() {
        LANGUAGES[1].1
    } else {
        &translate.target_language
    };
    polish::row("language:", theme.primary(language));
    if translate.custom_prompt().is_some() {
        polish::row("", theme.warn(PROMPT_WINS));
    }
    polish::endpoint_rows(config);
    polish::key_rows(config);
    polish::print_detected();
    let next = if !translate.enabled {
        setup_step("choose language, key and provider, and turn it on")
    } else if polish::lacks_key(config) {
        setup_step("translate is on, but has no API key")
    } else if conflict {
        setup_step("choose another translate key")
    } else {
        setup_step("change the language, key or provider")
    };
    print!("{}", theme.checklist("Next", &[next]));
    Ok(())
}

fn setup() -> Result<()> {
    if !std::io::stdin().is_terminal() {
        bail!("`rwave translate setup` needs a terminal; use `rwave config set` in scripts");
    }
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    let theme = Theme::stderr();
    eprintln!(
        "{}  {}",
        theme.focus("Translation setup"),
        theme.secondary("nothing is saved before the last question")
    );
    let header = |step, title: &str| eprintln!("\n{}", theme.step_header(step, 4, title, ""));
    header(1, "Target language");
    ask_language(&mut file)?;
    header(2, "Trigger key");
    ask_key(&mut file)?;
    let step = std::cell::Cell::new(3);
    let keychain = ask_llm(&mut file, |title| header(step.replace(4), title))?;
    file.set("translate.enabled", "true")?;
    keychain.apply(&POLISH)?;
    file.save(&path)?;
    eprintln!("\ntranslate is on; saved {}", path.display());
    if let Some(usage) = usage(&file.config) {
        eprintln!("{}", theme.secondary(usage));
    }
    let mut next: Vec<_> = restart_step().into_iter().collect();
    next.push((
        "rwave doctor --check-api".into(),
        "test the provider and the key",
    ));
    print_next(&next);
    Ok(())
}

pub fn ask_language(file: &mut ConfigFile) -> Result<()> {
    let current = file.config.translate.target_language.clone();
    let mut labels = LANGUAGES.map(|(_, label)| label).to_vec();
    labels.push("Custom...");
    let position = LANGUAGES
        .iter()
        .position(|(value, _)| value.eq_ignore_ascii_case(&current));
    let chosen = select("Translate to", &labels, position.unwrap_or(LANGUAGES.len()))?;
    let language = match LANGUAGES.get(chosen) {
        Some((value, _)) => (*value).to_owned(),
        None => {
            let default = if position.is_none() { &*current } else { "" };
            input("Language, e.g. French", default, |text| {
                if text.is_empty() {
                    bail!("enter the name of a language");
                }
                Ok(())
            })?
        }
    };
    file.set_string("translate.target_language", &language)?;
    if file.config.translate.custom_prompt().is_some() {
        eprintln!("{}", Theme::stderr().warn(PROMPT_WINS));
    }
    Ok(())
}

pub fn ask_key(file: &mut ConfigFile) -> Result<()> {
    let hotkey = file.config.hotkey.key;
    let mut keys = KEYS.to_vec();
    keys.retain(|(key, ..)| !key.conflicts_with(hotkey));
    let labels: Vec<_> = keys.iter().map(|(_, _, label)| label).collect();
    let current = keys
        .iter()
        .position(|(key, ..)| *key == file.config.translate.key)
        .unwrap_or(0);
    let chosen = select("Tap while recording", &labels, current)?;
    file.set("translate.key", keys[chosen].1)
}

/// Asks for the LLM that translation shares with polish, without turning polish on. `header`
/// announces the two parts.
pub fn ask_llm(file: &mut ConfigFile, header: impl Fn(&str)) -> Result<KeychainChange> {
    let theme = Theme::stderr();
    header("LLM provider");
    eprintln!("{}", theme.secondary("shared with `rwave polish`"));
    let key = secrets::resolve(&POLISH, &file.config);
    if !polish::lacks_key(&file.config) {
        let model = &file.config.polish.model;
        let keep = format!("Keep {}, {model}", polish::provider_name(&file.config));
        // A variable of this shell does not reach the service, and the setup can import it.
        let default = usize::from(matches!(key, Some((_, Source::Env(_)))));
        let options = [&*keep, "Choose a provider and key"];
        if select("LLM", &options, default)? == 0 {
            header("API key");
            let kept = match &key {
                Some((key, source)) => format!("keeping {} from {source}", mask(&key.0)),
                None => "none needed for a local server".into(),
            };
            eprintln!("{}", theme.secondary(kept));
            return Ok(KeychainChange::Keep);
        }
    }
    let previous_url = file.config.polish.base_url.clone();
    polish::choose_provider(file)?;
    header("API key");
    api_key::ask(file, &POLISH, &previous_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_keys_and_languages_are_valid_settings() {
        for (key, name, _) in KEYS {
            let mut file = ConfigFile::parse("").unwrap();
            file.set("translate.key", name).unwrap();
            assert_eq!(file.config.translate.key, key, "{name}");
        }
        for (language, label) in LANGUAGES {
            let config = TranslateConfig {
                target_language: language.into(),
                ..TranslateConfig::default()
            };
            assert_eq!(config.is_auto(), label.starts_with("Auto"));
        }
    }
}

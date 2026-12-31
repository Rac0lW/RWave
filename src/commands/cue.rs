use crate::audio::cue::{self, Cue, CueSpec, MAX_LENGTH};
use crate::cli::CueCommand;
use crate::config::{AudioConfig, Config, ConfigFile};
use crate::paths;
use crate::theme::Theme;
use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::time::Duration;

pub fn run(command: CueCommand) -> Result<()> {
    match command {
        CueCommand::List => {
            print!("{}", listing(&Config::load()?.audio, Theme::stdout()));
            Ok(())
        }
        CueCommand::Test { spec } => test(&Config::load()?.audio, spec.as_deref()),
        CueCommand::Set { cue, spec } => set(cue, &spec),
    }
}

fn parse(text: &str) -> Result<CueSpec> {
    CueSpec::parse(text).context("not a usable cue; `rwasr cue list` shows the choices")
}

fn listing(config: &AudioConfig, theme: Theme) -> String {
    let assigned: Vec<_> = Cue::ALL
        .into_iter()
        .map(|cue| (cue, CueSpec::parse(cue.configured(config)).ok()))
        .collect();
    let users = |spec: &CueSpec| {
        let names: Vec<_> = assigned
            .iter()
            .filter(|(_, used)| used.as_ref() == Some(spec))
            .map(|(cue, _)| cue.name())
            .collect();
        names.join(", ")
    };
    let mut out = format!(
        "{}\n",
        theme.muted(format!("  {:<12} {:<20} USED FOR", "CUE", "SOUND"))
    );
    let row = |name: &str, about: &str, used: String| {
        if used.is_empty() {
            format!("  {:<12} {}\n", theme.primary(name), theme.secondary(about))
        } else {
            format!(
                "{} {:<12} {:<20} {}\n",
                theme.focus('*'),
                theme.focus(name),
                theme.secondary(about),
                theme.focus(used)
            )
        }
    };
    out += &row("default", "built-in chime", users(&CueSpec::Default));
    out += &row("none", "silent", users(&CueSpec::Silent));
    for sound in cue::system_sounds() {
        let length = cue::length(&sound.path).map_or_else(|_| "unreadable".into(), seconds);
        let name = sound.name.clone();
        out += &row(&name, &length, users(&CueSpec::System(sound)));
    }
    for (cue, spec) in &assigned {
        let text = cue.configured(config);
        match spec {
            Some(CueSpec::File(_)) => out += &row(text, "audio file", cue.name().into()),
            None => {
                let _ = writeln!(
                    out,
                    "{} {} cannot be used for {}; the default plays instead",
                    theme.warn('!'),
                    theme.focus(text),
                    cue.name()
                );
            }
            Some(_) => {}
        }
    }
    let hint = format!(
        "An audio file works too: `rwasr cue set start ~/Sounds/ding.wav` (WAV, AIFF, MP3, M4A, FLAC, OGG Vorbis).\n\
         Recording starts after the start cue has ended. Sounds are cut off after {} seconds.",
        MAX_LENGTH.as_secs()
    );
    let _ = writeln!(out, "\n{}", theme.secondary(hint));
    if !config.cue_sounds {
        let _ = writeln!(out, "{}", theme.warn(CUES_OFF));
    }
    out
}

const CUES_OFF: &str = "Cues are turned off: `rwasr config set audio.cue_sounds true`";

fn seconds(length: Duration) -> String {
    format!("{:.2} s", length.as_secs_f64())
}

fn test(config: &AudioConfig, spec: Option<&str>) -> Result<()> {
    let play = |cue: Cue| {
        let text = cue.configured(config);
        eprintln!("{}: {text}", cue.name());
        cue::play_spec(&parse(text)?, cue, config.cue_volume)
    };
    match spec {
        None => {
            play(Cue::Start)?;
            std::thread::sleep(Duration::from_millis(400));
            play(Cue::Stop)?;
        }
        Some(text) => match Cue::ALL.into_iter().find(|c| c.name() == text) {
            Some(cue) => play(cue)?,
            None => cue::play_spec(&parse(text)?, Cue::Start, config.cue_volume)?,
        },
    }
    if !config.cue_sounds {
        eprintln!("{}", Theme::stderr().warn(CUES_OFF));
    }
    Ok(())
}

fn set(cue: Cue, text: &str) -> Result<()> {
    let spec = parse(text)?;
    if let CueSpec::File(_) = spec {
        cue::check(&spec)?;
    }
    let path = paths::config_file();
    let mut file = ConfigFile::open(&path)?;
    let value = spec.to_config()?;
    file.set_string(&cue.config_key(), &value)?;
    file.save(&path)?;
    let theme = Theme::stderr();
    eprintln!("{} cue: {}", cue.name(), theme.primary(value));
    if !file.config.audio.cue_sounds {
        eprintln!("{}", theme.warn(CUES_OFF));
    }
    eprintln!(
        "{}",
        theme.secondary("a running service needs `rwasr service restart`")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_marks_what_is_in_use() {
        let config = AudioConfig {
            start_cue: "pop".into(),
            cancel_cue: "/no/such.wav".into(),
            ..AudioConfig::default()
        };
        let plain = listing(&config, Theme { enabled: false });
        let line = |name: &str| {
            let found = plain.lines().find(|l| l[2..].starts_with(name));
            found.unwrap_or_else(|| panic!("{name}: {plain}"))
        };
        assert!(line("Pop").starts_with("* ") && line("Pop").ends_with(" start"));
        assert!(line("default").starts_with("* ") && line("default").ends_with(" stop"));
        assert!(line("Tink").starts_with("  ") && line("none").starts_with("  "));
        assert!(line("/no/such.wav").contains("cannot be used for cancel"));
        assert!(!plain.contains('\x1b'));
        let colored = listing(&config, Theme { enabled: true });
        assert_eq!(console::strip_ansi_codes(&colored), plain);
    }
}

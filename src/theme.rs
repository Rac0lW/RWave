//! The blue palette of everything rwasr prints for people. Output for programs never uses it.
use clap::builder::styling::{Ansi256Color, Color, Style as ClapStyle, Styles};
use console::{Style, StyledObject};
use dialoguer::theme::ColorfulTheme;
use std::ffi::OsString;
use std::fmt::Display;
use std::io::IsTerminal;

const ICE: u8 = 81;
const SKY: u8 = 39;
const AZURE: u8 = 33;
const PERIWINKLE: u8 = 68;
const SLATE: u8 = 67;
const GREEN: u8 = 71;
const AMBER: u8 = 179;
const CORAL: u8 = 167;

/// A command to run next, and what it is for.
pub type NextStep = (String, &'static str);

/// Styles text for one output stream, or leaves it alone if that stream takes no colors.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub enabled: bool,
}

impl Theme {
    pub fn stdout() -> Self {
        Self::detect(std::io::stdout().is_terminal())
    }

    pub fn stderr() -> Self {
        Self::detect(std::io::stderr().is_terminal())
    }

    fn detect(is_terminal: bool) -> Self {
        Self {
            enabled: is_terminal && allowed(|name| std::env::var_os(name)),
        }
    }

    /// L1: what needs attention, is active or comes next.
    pub fn focus<T>(self, text: T) -> StyledObject<T> {
        self.style(ICE).bold().apply_to(text)
    }

    /// L2: names, ids and values the user has chosen.
    pub fn primary<T>(self, text: T) -> StyledObject<T> {
        self.style(SKY).apply_to(text)
    }

    /// L3: hints, labels, sizes and durations.
    pub fn secondary<T>(self, text: T) -> StyledObject<T> {
        self.style(PERIWINKLE).apply_to(text)
    }

    /// L4: defaults, timestamps and whatever is absent.
    pub fn muted<T>(self, text: T) -> StyledObject<T> {
        self.style(SLATE).dim().apply_to(text)
    }

    pub fn ok<T>(self, text: T) -> StyledObject<T> {
        self.style(GREEN).apply_to(text)
    }

    pub fn warn<T>(self, text: T) -> StyledObject<T> {
        self.style(AMBER).apply_to(text)
    }

    pub fn err<T>(self, text: T) -> StyledObject<T> {
        self.style(CORAL).bold().apply_to(text)
    }

    /// An entry of a numbered list, counted from 0. The first one is what to do now and the
    /// brightest; the others recede in order.
    pub fn step(self, index: usize, text: impl Display) -> String {
        let marker = if index == 0 { '▸' } else { ' ' };
        let line = format!("{marker} {}. {text}", index + 1);
        self.step_style(index).apply_to(line).to_string()
    }

    /// A `step` that is a command, with what it does in a second column.
    pub fn step_item(self, index: usize, command: &str, detail: &str) -> String {
        let command = self.step(index, format_args!("{command:<34}"));
        format!("{command} {}", self.secondary(detail))
    }

    /// The title of the step that is being worked on, e.g. `[2/6] Hotkey  required`.
    pub fn step_header(self, current: usize, total: usize, title: &str, tag: &str) -> String {
        let title = self.focus(format!("[{current}/{total}] {title}"));
        if tag.is_empty() {
            return title.to_string();
        }
        format!("{title}  {}", self.secondary(tag))
    }

    /// The commands to run next, in order. Empty without any.
    pub fn checklist(self, title: &str, steps: &[NextStep]) -> String {
        if steps.is_empty() {
            return String::new();
        }
        let mut out = format!("\n{}\n", self.focus(title));
        for (i, (command, detail)) in steps.iter().enumerate() {
            out += &format!("{}\n", self.step_item(i, command, detail));
        }
        out
    }

    fn step_style(self, index: usize) -> Style {
        match index {
            0 => self.style(ICE).bold(),
            1 => self.style(SKY).bold(),
            2 => self.style(AZURE),
            3 => self.style(PERIWINKLE),
            _ => self.style(SLATE).dim(),
        }
    }

    fn style(self, color: u8) -> Style {
        // console would otherwise decide by its own rules, which include CLICOLOR_FORCE.
        Style::new().color256(color).force_styling(self.enabled)
    }
}

fn allowed(var: impl Fn(&str) -> Option<OsString>) -> bool {
    var("NO_COLOR").is_none_or(|v| v.is_empty())
        && var("CLICOLOR").is_none_or(|v| v != "0")
        && var("TERM").is_none_or(|v| v != "dumb")
}

/// The look of interactive prompts, which dialoguer draws on stderr.
pub fn prompts() -> ColorfulTheme {
    let theme = Theme::stderr();
    let plain = Style::new().force_styling(theme.enabled);
    let text = |s: &str| s.to_owned();
    ColorfulTheme {
        defaults_style: theme.style(PERIWINKLE),
        prompt_style: plain.clone().bold(),
        prompt_prefix: theme.focus(text("?")),
        prompt_suffix: theme.muted(text("›")),
        success_prefix: theme.primary(text("✔")),
        success_suffix: theme.muted(text("·")),
        error_prefix: theme.err(text("✘")),
        error_style: theme.style(CORAL),
        hint_style: theme.style(PERIWINKLE),
        values_style: theme.style(SKY),
        active_item_style: theme.style(ICE).bold(),
        inactive_item_style: plain,
        active_item_prefix: theme.focus(text("❯")),
        ..ColorfulTheme::default()
    }
}

/// The look of `--help` and usage errors.
pub const HELP: Styles = {
    const fn fg(color: u8) -> ClapStyle {
        ClapStyle::new().fg_color(Some(Color::Ansi256(Ansi256Color(color))))
    }
    Styles::styled()
        .header(fg(ICE).bold())
        .usage(fg(ICE).bold())
        .literal(fg(SKY))
        .placeholder(fg(PERIWINKLE))
        .context(fg(SLATE).dimmed())
        .context_value(fg(PERIWINKLE))
        .valid(fg(SKY))
        .invalid(fg(SLATE).dimmed())
        .error(fg(CORAL).bold())
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_need_a_terminal_and_no_objection() {
        let with = |name: &'static str, value: &'static str| {
            allowed(move |asked| (asked == name).then(|| value.into()))
        };
        assert!(allowed(|_| None));
        assert!(with("NO_COLOR", "") && with("CLICOLOR", "1"));
        assert!(!with("NO_COLOR", "1") && !with("NO_COLOR", "0"));
        assert!(!with("CLICOLOR", "0") && !with("TERM", "dumb"));
        assert!(!Theme::detect(false).enabled);
    }

    #[test]
    fn tiers_are_distinct_and_vanish_when_disabled() {
        let tiers = |enabled| {
            let t = Theme { enabled };
            [
                t.focus("x"),
                t.primary("x"),
                t.secondary("x"),
                t.muted("x"),
                t.ok("x"),
                t.warn("x"),
                t.err("x"),
            ]
            .map(|s| s.to_string())
        };
        assert_eq!(tiers(false), ["x"; 7]);
        let colored = tiers(true);
        assert_eq!(colored[0], "\x1b[38;5;81m\x1b[1mx\x1b[0m");
        assert_eq!(colored[1], "\x1b[38;5;39mx\x1b[0m");
        assert_eq!(colored[2], "\x1b[38;5;68mx\x1b[0m");
        assert_eq!(colored[3], "\x1b[38;5;67m\x1b[2mx\x1b[0m");
    }

    #[test]
    fn steps_fade_in_order_and_are_plain_when_disabled() {
        let colored = Theme { enabled: true };
        let codes = [
            "81m\x1b[1",
            "39m\x1b[1",
            "33",
            "68",
            "67m\x1b[2",
            "67m\x1b[2",
        ];
        for (i, code) in codes.into_iter().enumerate() {
            let marker = if i == 0 { '▸' } else { ' ' };
            assert_eq!(
                colored.step(i, "x"),
                format!("\x1b[38;5;{code}m{marker} {}. x\x1b[0m", i + 1)
            );
        }
        let plain = Theme { enabled: false };
        assert_eq!(plain.step(0, "x"), "▸ 1. x");
        assert_eq!(
            plain.step_header(2, 6, "Hotkey", "required"),
            "[2/6] Hotkey  required"
        );
        assert_eq!(plain.step_header(1, 3, "Provider", ""), "[1/3] Provider");
        let steps = [("a".into(), "first"), ("b".into(), "second")];
        let list = plain.checklist("Next", &steps);
        assert_eq!(
            list,
            format!("\nNext\n▸ 1. {:<34} first\n  2. {:<34} second\n", "a", "b")
        );
        assert_eq!(
            console::strip_ansi_codes(&colored.checklist("Next", &steps)),
            list
        );
        assert_eq!(colored.checklist("Next", &[]), "");
    }
}

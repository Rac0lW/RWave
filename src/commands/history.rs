use super::confirm;
use crate::cli::{ExportFormat, HistoryCommand, HistoryFilter, HistoryListArgs};
use crate::history::{Date, Filter, HistoryEntry, Store};
use crate::paths;
use crate::platform::macos::paste;
use crate::theme::Theme;
use anyhow::{Context, Result, bail};
use std::fmt::Write as _;
use std::io::{ErrorKind, IsTerminal, Write as _};
use std::path::{Path, PathBuf};

/// Longer texts are cut in a listing on a terminal.
const LINE_CHARS: usize = 80;

pub fn run(command: HistoryCommand) -> Result<()> {
    let store = Store::current();
    match command {
        HistoryCommand::List(args) => list(&store, args),
        HistoryCommand::Show { id } => print(&details(&find(&store, id)?, Theme::stdout())),
        HistoryCommand::Copy { id, raw } => {
            let entry = find(&store, id)?;
            paste::copy(chosen(&entry, raw))?;
            eprintln!("copied #{} to the clipboard", entry.id);
            Ok(())
        }
        HistoryCommand::Export {
            format,
            output,
            filter,
            limit,
            raw,
        } => {
            let entries = self::filter(filter, limit).apply(store.entries()?);
            let format = format
                .or_else(|| format_of(output.as_deref()?))
                .unwrap_or(ExportFormat::Json);
            export(&entries, format, raw, output)
        }
        HistoryCommand::Clear { before, yes } => clear(&store, before.as_ref(), yes),
        HistoryCommand::Path => print(&format!("{}\n", store.path().display())),
    }
}

fn filter(args: HistoryFilter, limit: Option<usize>) -> Filter {
    Filter {
        search: args.search,
        engine: args.engine,
        since: args.since,
        limit,
    }
}

fn list(store: &Store, args: HistoryListArgs) -> Result<()> {
    let limit = (args.limit > 0).then_some(args.limit);
    let entries = filter(args.filter, limit).apply(store.entries()?);
    if args.json {
        return print(&render(&entries, ExportFormat::Json, args.raw)?);
    }
    if entries.is_empty() {
        eprintln!("no matching history entries");
        return Ok(());
    }
    let max = std::io::stdout().is_terminal().then_some(LINE_CHARS);
    print(&listing(&entries, args.raw, max, Theme::stdout()))
}

fn listing(entries: &[HistoryEntry], raw: bool, max_chars: Option<usize>, theme: Theme) -> String {
    let mut out = String::new();
    for e in entries {
        let words: Vec<_> = chosen(e, raw).split_whitespace().collect();
        let mut text = words.join(" ");
        if let Some(max) = max_chars
            && let Some((cut, _)) = text.char_indices().nth(max)
        {
            text.truncate(cut);
            text.push('…');
        }
        let time = e.time().get(..5).unwrap_or_default();
        let _ = writeln!(
            out,
            "{:>5}  {}  {:<10}  {text}",
            theme.primary(e.id),
            theme.muted(format!("{} {time}", e.date())),
            theme.secondary(e.engine.name())
        );
    }
    out
}

/// The latest entry without an `id`.
fn find(store: &Store, id: Option<u64>) -> Result<HistoryEntry> {
    let mut entries = store.entries()?;
    match id {
        Some(id) => entries
            .into_iter()
            .find(|e| e.id == id)
            .with_context(|| format!("there is no history entry {id}")),
        None => entries.pop().context("the history is empty"),
    }
}

fn chosen(entry: &HistoryEntry, raw: bool) -> &str {
    if raw { &entry.raw_text } else { &entry.text }
}

fn details(e: &HistoryEntry, theme: Theme) -> String {
    let mut out = String::new();
    let head = [
        ("id", theme.primary(e.id.to_string())),
        ("time", theme.muted(e.timestamp.clone())),
    ];
    let rest = metadata(e)
        .into_iter()
        .map(|(name, value)| (name, theme.secondary(value)));
    for (name, value) in head.into_iter().chain(rest) {
        let _ = writeln!(out, "{:<11} {value}", theme.muted(format!("{name}:")));
    }
    let _ = write!(out, "\n{}\n", e.text);
    if e.raw_text != e.text {
        let _ = write!(out, "\n{}\n{}\n", theme.muted("raw:"), e.raw_text);
    }
    out
}

fn metadata(e: &HistoryEntry) -> Vec<(&'static str, String)> {
    let seconds = |ms: u64| format!("{:.1} s", ms as f64 / 1000.0);
    let mut fields = vec![
        ("source", e.source.name().to_owned()),
        ("engine", format!("{} ({})", e.engine.name(), e.model)),
    ];
    fields.extend(e.language.clone().map(|l| ("language", l)));
    fields.extend(e.target_app.clone().map(|a| ("app", a)));
    fields.push(("audio", seconds(e.duration_ms)));
    fields.push(("took", seconds(e.elapsed_ms)));
    fields.push(("polished", if e.polished { "yes" } else { "no" }.into()));
    if e.translated {
        fields.push(("translated", "yes".into()));
    }
    fields
}

fn format_of(path: &Path) -> Option<ExportFormat> {
    clap::ValueEnum::from_str(path.extension()?.to_str()?, true).ok()
}

fn export(
    entries: &[HistoryEntry],
    format: ExportFormat,
    raw: bool,
    output: Option<PathBuf>,
) -> Result<()> {
    let rendered = render(entries, format, raw)?;
    let Some(path) = output else {
        return print(&rendered);
    };
    // A bare file name has an empty parent directory.
    paths::write_atomic(&std::path::absolute(&path)?, rendered.as_bytes())?;
    eprintln!("wrote {} entries to {}", entries.len(), path.display());
    Ok(())
}

/// `raw` matters for the formats that hold only one text by default, `txt` and `md`.
fn render(entries: &[HistoryEntry], format: ExportFormat, raw: bool) -> Result<String> {
    let mut out = String::new();
    match format {
        ExportFormat::Json => {
            out = serde_json::to_string_pretty(entries)?;
            out.push('\n');
        }
        ExportFormat::Jsonl => {
            for e in entries {
                out += &serde_json::to_string(e)?;
                out.push('\n');
            }
        }
        ExportFormat::Csv => {
            out += "id,timestamp,source,engine,model,language,duration_ms,elapsed_ms,polished,target_app,text,raw_text\r\n";
            for e in entries {
                let row = [
                    &e.id.to_string(),
                    &e.timestamp,
                    e.source.name(),
                    e.engine.name(),
                    &e.model,
                    e.language.as_deref().unwrap_or_default(),
                    &e.duration_ms.to_string(),
                    &e.elapsed_ms.to_string(),
                    &e.polished.to_string(),
                    e.target_app.as_deref().unwrap_or_default(),
                    &e.text,
                    &e.raw_text,
                ];
                out += &row.map(csv_field).join(",");
                out += "\r\n";
            }
        }
        ExportFormat::Md => markdown(&mut out, entries, raw),
        ExportFormat::Txt => {
            for e in entries {
                out += chosen(e, raw);
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// RFC 4180.
fn csv_field(text: &str) -> String {
    if text.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_owned()
    }
}

fn markdown(out: &mut String, entries: &[HistoryEntry], raw: bool) {
    *out += "# Dictation history\n";
    let mut day = "";
    for e in entries {
        if e.date() != day {
            day = e.date();
            let _ = write!(out, "\n## {day}\n");
        }
        let fields: Vec<_> = metadata(e)
            .into_iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect();
        let _ = write!(
            out,
            "\n### {} (#{})\n\n*{}*\n\n{}\n",
            e.time(),
            e.id,
            fields.join(", "),
            e.text
        );
        if raw {
            *out += "\nRaw transcript:\n\n";
            for line in e.raw_text.lines() {
                let _ = writeln!(out, "> {line}");
            }
        }
    }
}

fn clear(store: &Store, before: Option<&Date>, yes: bool) -> Result<()> {
    if !yes {
        if !std::io::stdin().is_terminal() {
            bail!("pass --yes to clear the history without a terminal");
        }
        let question = match before {
            Some(day) => format!("Delete all history entries from before {day}?"),
            None => "Delete the whole history?".into(),
        };
        if !confirm(&question, false)? {
            return Ok(());
        }
    }
    eprintln!("deleted {} entries", store.clear(before)?);
    Ok(())
}

/// Unlike `print!`, accepts that a reader such as `head` stops early.
fn print(text: &str) -> Result<()> {
    match std::io::stdout().lock().write_all(text.as_bytes()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => Err(e.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::tests::entry;

    const PLAIN: Theme = Theme { enabled: false };

    fn sample() -> Vec<HistoryEntry> {
        let mut first = entry("2026-12-30", "say \"hi\", then\nleave");
        first.id = 1;
        let mut second = entry("2026-12-31", "plain");
        second.id = 2;
        second.language = None;
        second.target_app = None;
        vec![first, second]
    }

    #[test]
    fn json_formats_read_back_unchanged() {
        let entries = sample();
        let json = render(&entries, ExportFormat::Json, false).unwrap();
        let back: Vec<HistoryEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entries);
        let jsonl = render(&entries, ExportFormat::Jsonl, false).unwrap();
        let back: Vec<HistoryEntry> = jsonl
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(back, entries);
        assert_eq!(render(&[], ExportFormat::Json, false).unwrap(), "[]\n");
    }

    #[test]
    fn translations_are_marked() {
        let mut entries = sample();
        let plain = serde_json::to_string(&entries[0]).unwrap();
        assert!(!plain.contains("translated"), "{plain}");
        assert!(!details(&entries[0], PLAIN).contains("translated"));
        entries[0].translated = true;
        assert!(details(&entries[0], PLAIN).contains("translated: yes\n"));
        let md = render(&entries, ExportFormat::Md, false).unwrap();
        assert_eq!(md.matches("polished: yes, translated: yes*").count(), 1);
        let json = render(&entries, ExportFormat::Json, false).unwrap();
        let back: Vec<HistoryEntry> = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entries);
    }

    #[test]
    fn csv_quotes_what_rfc_4180_requires() {
        let csv = render(&sample(), ExportFormat::Csv, false).unwrap();
        let (_, rows) = csv.split_once("\r\n").unwrap();
        assert_eq!(
            rows,
            "1,2026-12-30T22:25:00+08:00,listen,sensevoice,sensevoice-small,en,1500,80,true,Notes,\"say \"\"hi\"\", then\nleave\",\"um say \"\"hi\"\", then\nleave\"\r\n\
             2,2026-12-31T22:25:00+08:00,listen,sensevoice,sensevoice-small,,1500,80,true,,plain,um plain\r\n"
        );
    }

    #[test]
    fn markdown_groups_by_day_and_adds_the_raw_text_on_request() {
        let md = render(&sample(), ExportFormat::Md, true).unwrap();
        assert_eq!(
            md,
            "# Dictation history\n\
             \n## 2026-12-30\n\
             \n### 22:25:00 (#1)\n\
             \n*source: listen, engine: sensevoice (sensevoice-small), language: en, app: Notes, audio: 1.5 s, took: 0.1 s, polished: yes*\n\
             \nsay \"hi\", then\nleave\n\
             \nRaw transcript:\n\n> um say \"hi\", then\n> leave\n\
             \n## 2026-12-31\n\
             \n### 22:25:00 (#2)\n\
             \n*source: listen, engine: sensevoice (sensevoice-small), audio: 1.5 s, took: 0.1 s, polished: yes*\n\
             \nplain\n\
             \nRaw transcript:\n\n> um plain\n"
        );
        let short = render(&sample(), ExportFormat::Md, false).unwrap();
        assert!(!short.contains("um plain"));
    }

    #[test]
    fn txt_holds_one_of_the_texts() {
        let entries = &sample()[1..];
        assert_eq!(
            render(entries, ExportFormat::Txt, false).unwrap(),
            "plain\n"
        );
        assert_eq!(
            render(entries, ExportFormat::Txt, true).unwrap(),
            "um plain\n"
        );
    }

    #[test]
    fn listings_have_one_line_per_entry() {
        let mut entries = sample();
        assert_eq!(
            listing(&entries, false, None, PLAIN),
            "    1  2026-12-30 22:25  sensevoice  say \"hi\", then leave\n    2  2026-12-31 22:25  sensevoice  plain\n"
        );
        entries[1].text = "中文字符".into();
        assert!(listing(&entries[1..], false, Some(2), PLAIN).ends_with("  中文…\n"));
        assert!(listing(&entries[1..], false, Some(4), PLAIN).ends_with("  中文字符\n"));
    }

    #[test]
    fn colors_do_not_change_the_text() {
        let colors = Theme { enabled: true };
        let entries = sample();
        let listed = listing(&entries, false, None, colors);
        assert!(
            listed.starts_with("\x1b[38;5;39m    1\x1b[0m  "),
            "{listed:?}"
        );
        for (colored, plain) in [
            (listed, listing(&entries, false, None, PLAIN)),
            (details(&entries[0], colors), details(&entries[0], PLAIN)),
        ] {
            assert_ne!(colored, plain);
            assert_eq!(console::strip_ansi_codes(&colored), plain);
        }
    }

    #[test]
    fn the_latest_entry_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path().join("history.jsonl"));
        assert!(find(&store, None).is_err());
        for text in ["one", "two"] {
            store.append(entry("2026-12-31", text), 0).unwrap();
        }
        assert_eq!(find(&store, None).unwrap().text, "two");
        assert_eq!(find(&store, Some(1)).unwrap().text, "one");
        assert!(find(&store, Some(3)).is_err());
    }
}

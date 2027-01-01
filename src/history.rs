//! Every dictated text, one JSON object per line.
use crate::config::{Config, EngineKind, HistoryConfig};
use crate::paths;
use crate::pipeline::Outcome;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{ErrorKind, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HistorySource {
    Listen,
    Record,
    Transcribe,
}

impl HistorySource {
    pub fn name(self) -> &'static str {
        match self {
            Self::Listen => "listen",
            Self::Record => "record",
            Self::Transcribe => "transcribe",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    /// Set by [`Store::append`].
    pub id: u64,
    /// RFC 3339 with the local offset at the time of dictation.
    pub timestamp: String,
    pub source: HistorySource,
    pub engine: EngineKind,
    pub model: String,
    pub language: Option<String>,
    /// Length of the audio.
    pub duration_ms: u64,
    /// Time spent on recognition and polish or translation.
    pub elapsed_ms: u64,
    pub raw_text: String,
    pub text: String,
    pub polished: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub translated: bool,
    pub target_app: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl HistoryEntry {
    /// The local calendar day, `YYYY-MM-DD`.
    pub fn date(&self) -> &str {
        self.timestamp.get(..10).unwrap_or(&self.timestamp)
    }

    /// The local time of day, `HH:MM:SS`.
    pub fn time(&self) -> &str {
        self.timestamp.get(11..19).unwrap_or_default()
    }
}

/// A valid `YYYY-MM-DD`. Such strings sort by time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Date(String);

impl FromStr for Date {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let valid = || {
            let bytes = text.as_bytes();
            let shape = bytes.len() == 10
                && bytes.iter().enumerate().all(|(i, b)| match i {
                    4 | 7 => *b == b'-',
                    _ => b.is_ascii_digit(),
                });
            if !shape {
                return None;
            }
            let year: u32 = text[..4].parse().ok()?;
            let month: u32 = text[5..7].parse().ok()?;
            let day: u32 = text[8..].parse().ok()?;
            let leap =
                year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
            let days = match month {
                1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                4 | 6 | 9 | 11 => 30,
                2 if leap => 29,
                2 => 28,
                _ => return None,
            };
            (1..=days).contains(&day).then_some(())
        };
        valid()
            .map(|()| Self(text.to_owned()))
            .ok_or_else(|| "expected a date such as 2026-12-31".into())
    }
}

impl std::fmt::Display for Date {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Default)]
pub struct Filter {
    /// Case-insensitive, matched against the final and the raw text.
    pub search: Option<String>,
    pub engine: Option<EngineKind>,
    pub since: Option<Date>,
    /// Keep only the newest matches.
    pub limit: Option<usize>,
}

impl Filter {
    pub fn apply(&self, mut entries: Vec<HistoryEntry>) -> Vec<HistoryEntry> {
        let search = self.search.as_ref().map(|s| s.to_lowercase());
        entries.retain(|e| {
            search.as_ref().is_none_or(|s| {
                e.text.to_lowercase().contains(s) || e.raw_text.to_lowercase().contains(s)
            }) && self.engine.is_none_or(|engine| e.engine == engine)
                && self
                    .since
                    .as_ref()
                    .is_none_or(|since| e.date() >= &*since.0)
        });
        if let Some(limit) = self.limit {
            entries.drain(..entries.len().saturating_sub(limit));
        }
        entries
    }
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn current() -> Self {
        Self::at(paths::data_dir().join("history.jsonl"))
    }

    pub fn at(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// All readable entries, oldest first. Damaged lines are skipped with a warning.
    pub fn entries(&self) -> Result<Vec<HistoryEntry>> {
        let bytes = self.read()?;
        let total = lines(&bytes).count();
        let entries: Vec<HistoryEntry> = lines(&bytes)
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect();
        if entries.len() < total {
            tracing::warn!(
                "skipped {} unreadable lines in {}",
                total - entries.len(),
                self.path.display()
            );
        }
        Ok(entries)
    }

    /// Gives `entry` the next id, stores it, and drops the oldest entries beyond `max_entries`
    /// (0 keeps everything).
    pub fn append(&self, mut entry: HistoryEntry, max_entries: usize) -> Result<u64> {
        /// A line from a newer version may not parse in full, but its id must not be reused.
        #[derive(Deserialize)]
        struct Id {
            id: u64,
        }
        let _lock = self.lock()?;
        let bytes = self.read()?;
        let last = lines(&bytes)
            .filter_map(|line| serde_json::from_slice::<Id>(line).ok())
            .map(|line| line.id)
            .max();
        entry.id = last.unwrap_or(0) + 1;
        let mut line = serde_json::to_vec(&entry)?;
        line.push(b'\n');

        let count = lines(&bytes).count() + 1;
        if max_entries > 0 && count > max_entries {
            let mut kept: Vec<u8> = lines(&bytes)
                .skip(count - max_entries)
                .flat_map(|line| [line, b"\n"])
                .flatten()
                .copied()
                .collect();
            kept.extend(line);
            paths::write_atomic(&self.path, &kept)?;
            return Ok(entry.id);
        }
        // A crash or a full disk can leave the last line unfinished.
        if bytes.last().is_some_and(|b| *b != b'\n') {
            line.insert(0, b'\n');
        }
        let context = || format!("writing {}", self.path.display());
        File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(&self.path)
            .and_then(|mut file| file.write_all(&line))
            .with_context(context)?;
        Ok(entry.id)
    }

    /// Deletes everything, or only entries from before a day. Returns how many entries went.
    pub fn clear(&self, before: Option<&Date>) -> Result<usize> {
        if !self.path.exists() {
            return Ok(0);
        }
        let _lock = self.lock()?;
        let bytes = self.read()?;
        let mut removed = 0;
        let mut kept = Vec::new();
        for line in lines(&bytes) {
            let expired = match (before, serde_json::from_slice::<HistoryEntry>(line)) {
                (None, _) => true,
                (Some(before), Ok(entry)) => entry.date() < &*before.0,
                (Some(_), Err(_)) => false,
            };
            if expired {
                removed += 1;
            } else {
                kept.extend_from_slice(line);
                kept.push(b'\n');
            }
        }
        if removed > 0 {
            paths::write_atomic(&self.path, &kept)?;
        }
        Ok(removed)
    }

    fn read(&self) -> Result<Vec<u8>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e).with_context(|| format!("reading {}", self.path.display())),
        }
    }

    /// The service and a command in a terminal may write at the same time. The lock is a file of
    /// its own because pruning replaces the history file.
    fn lock(&self) -> Result<File> {
        let path = self.path.with_extension("lock");
        let dir = path.parent().context("history path has no directory")?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let file = File::create(&path).with_context(|| format!("creating {}", path.display()))?;
        file.lock()?;
        Ok(file)
    }
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.trim_ascii().is_empty())
}

/// Adds finished transcriptions to the history, if the config wants one.
pub struct Recorder {
    store: Store,
    config: HistoryConfig,
    source: HistorySource,
    engine: EngineKind,
    model: String,
}

impl Recorder {
    pub fn new(config: &Config, source: HistorySource) -> Self {
        Self {
            store: Store::current(),
            config: config.history.clone(),
            source,
            engine: config.asr.engine,
            model: config.asr.model_name().to_owned(),
        }
    }

    /// A history that cannot be written must not get in the way of the text itself, so problems
    /// are only logged.
    pub fn record(&self, outcome: &Outcome, samples: usize, target_app: Option<String>) {
        if !self.config.enabled || outcome.text.trim().is_empty() {
            return;
        }
        let entry = HistoryEntry {
            id: 0,
            timestamp: now(),
            source: self.source,
            engine: self.engine,
            model: self.model.clone(),
            language: outcome.raw.language.clone(),
            duration_ms: samples as u64 * 1000 / u64::from(crate::asr::SAMPLE_RATE),
            elapsed_ms: outcome.elapsed.as_millis() as u64,
            raw_text: outcome.raw.text.clone(),
            text: outcome.text.clone(),
            polished: outcome.polished,
            translated: outcome.translated,
            target_app,
        };
        if let Err(e) = self.store.append(entry, self.config.max_entries) {
            tracing::warn!("not saved to the history: {e:#}");
        }
    }
}

fn now() -> String {
    // SAFETY: `tm` is plain data, and both pointers are valid for the calls. `localtime_r` only
    // fails for years that do not fit an `int`.
    let tm = unsafe {
        let seconds = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut tm);
        tm
    };
    let offset = tm.tm_gmtoff / 60;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        if offset < 0 { '-' } else { '+' },
        offset.abs() / 60,
        offset.abs() % 60
    )
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn entry(date: &str, text: &str) -> HistoryEntry {
        HistoryEntry {
            id: 0,
            timestamp: format!("{date}T22:25:00+08:00"),
            source: HistorySource::Listen,
            engine: EngineKind::SenseVoice,
            model: "sensevoice-small".into(),
            language: Some("en".into()),
            duration_ms: 1500,
            elapsed_ms: 80,
            raw_text: format!("um {text}"),
            text: text.into(),
            polished: true,
            translated: false,
            target_app: Some("Notes".into()),
        }
    }

    fn store(dir: &tempfile::TempDir) -> Store {
        Store::at(dir.path().join("new/history.jsonl"))
    }

    fn texts(entries: &[HistoryEntry]) -> Vec<&str> {
        entries.iter().map(|e| &*e.text).collect()
    }

    fn ids(store: &Store) -> Vec<u64> {
        store.entries().unwrap().iter().map(|e| e.id).collect()
    }

    #[test]
    fn appended_entries_come_back_with_rising_ids() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        assert!(store.entries().unwrap().is_empty());
        for (id, text) in [(1, "one\ntwo"), (2, "中文 \"quoted\"")] {
            assert_eq!(store.append(entry("2026-12-31", text), 0).unwrap(), id);
        }
        let entries = store.entries().unwrap();
        assert_eq!(texts(&entries), ["one\ntwo", "中文 \"quoted\""]);
        let expected = HistoryEntry {
            id: 1,
            ..entry("2026-12-31", "one\ntwo")
        };
        assert_eq!(entries[0], expected);
        let mode = store.path().metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn the_oldest_entries_are_pruned_and_ids_go_on() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        for _ in 0..5 {
            store.append(entry("2026-12-31", "x"), 3).unwrap();
        }
        assert_eq!(ids(&store), [3, 4, 5]);
        store.append(entry("2026-12-31", "x"), 1).unwrap();
        assert_eq!(ids(&store), [6]);
    }

    #[test]
    fn damaged_lines_are_skipped_and_do_not_swallow_the_next_entry() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        store.append(entry("2026-12-31", "before"), 0).unwrap();
        let mut file = File::options().append(true).open(store.path()).unwrap();
        file.write_all(b"\xff\xfe\n{\"id\":7,\"from\":\"the future\"}\n{\"id\":8,\"ti")
            .unwrap();
        assert_eq!(store.append(entry("2026-12-31", "after"), 0).unwrap(), 8);
        assert_eq!(texts(&store.entries().unwrap()), ["before", "after"]);
        assert_eq!(
            store.clear(Some(&"2027-01-01".parse().unwrap())).unwrap(),
            2
        );
        let left = std::fs::read(store.path()).unwrap();
        assert!(left.windows(10).any(|w| w == b"the future"));
    }

    #[test]
    fn concurrent_writers_get_distinct_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..10 {
                        store.append(entry("2026-12-31", "x"), 30).unwrap();
                    }
                });
            }
        });
        assert_eq!(ids(&store), (11..=40).collect::<Vec<u64>>());
    }

    #[test]
    fn filters_combine_and_the_limit_keeps_the_newest() {
        let mut cloud = entry("2026-03-01", "Hello cloud");
        cloud.engine = EngineKind::Cloud;
        let entries = vec![
            entry("2026-01-31", "hello january"),
            cloud,
            entry("2026-03-02", "HELLO march"),
            entry("2026-03-03", "bye"),
        ];
        let find = |filter: Filter| {
            let found = filter.apply(entries.clone());
            found.into_iter().map(|e| e.text).collect::<Vec<_>>()
        };
        let hello = || Some("hello".to_owned());
        assert_eq!(find(Filter::default()).len(), 4);
        assert_eq!(
            find(Filter {
                search: hello(),
                limit: Some(2),
                ..Filter::default()
            }),
            ["Hello cloud", "HELLO march"]
        );
        assert_eq!(
            find(Filter {
                search: hello(),
                engine: Some(EngineKind::SenseVoice),
                since: Some("2026-03-01".parse().unwrap()),
                limit: None,
            }),
            ["HELLO march"]
        );
        // "um" is only in the raw text.
        assert_eq!(
            find(Filter {
                search: Some("UM BYE".into()),
                ..Filter::default()
            }),
            ["bye"]
        );
    }

    #[test]
    fn clearing_can_spare_newer_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(&dir);
        assert_eq!(store.clear(None).unwrap(), 0);
        for date in ["2026-01-01", "2026-01-02", "2026-01-03"] {
            store.append(entry(date, date), 0).unwrap();
        }
        let day: Date = "2026-01-02".parse().unwrap();
        assert_eq!(store.clear(Some(&day)).unwrap(), 1);
        assert_eq!(ids(&store), [2, 3]);
        assert_eq!(store.clear(None).unwrap(), 2);
        assert!(store.entries().unwrap().is_empty());
    }

    #[test]
    fn dates_are_checked_against_the_calendar() {
        for good in ["2026-12-31", "2024-02-29", "2000-02-29"] {
            assert!(good.parse::<Date>().is_ok(), "{good}");
        }
        for bad in [
            "",
            "2026-1-1",
            "2026-13-01",
            "2026-02-29",
            "1900-02-29",
            "2026-04-31",
            "2026/01/01",
            "2026-01-00",
            "２０26-01-1",
        ] {
            assert!(bad.parse::<Date>().is_err(), "{bad}");
        }
    }

    #[test]
    fn timestamps_agree_with_the_date_command() {
        let read = || {
            let out = std::process::Command::new("/bin/date")
                .arg("+%Y-%m-%dT%H:%M:%S%z")
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        // The second may tick between the calls.
        let (before, ours, after) = (read(), now().replacen(':', "\0", 2), read());
        let ours = ours.replace(':', "").replace('\0', ":");
        assert!(before <= ours && ours <= after, "{before} {ours} {after}");
    }
}

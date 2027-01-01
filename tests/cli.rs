//! Runs the real binary in a home directory of its own. `security` and rwasr both follow `HOME`,
//! so neither the user's keychains nor their files are touched.
use std::path::Path;
use std::process::{Command, Output, Stdio};

struct Home(tempfile::TempDir);

impl Home {
    fn new() -> Self {
        Self(tempfile::tempdir_in("/tmp").unwrap())
    }

    fn path(&self) -> &Path {
        self.0.path()
    }

    fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("HOME", self.path())
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null());
        command
    }

    fn rwasr(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_rwasr"))
            .args(args)
            .output()
            .unwrap()
    }

    fn stdout(&self, args: &[&str]) -> String {
        let out = self.rwasr(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn with_env(&self, vars: &[(&str, &str)], args: &[&str]) -> (String, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_rwasr"))
            .args(args)
            .envs(vars.iter().copied())
            .output()
            .unwrap();
        (
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    fn security(&self, args: &[&str]) -> String {
        let out = self
            .command("/usr/bin/security")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// Makes an empty default keychain that disappears with this home.
    fn create_keychain(&self) {
        std::fs::create_dir_all(self.path().join("Library/Preferences")).unwrap();
        // Not `login.keychain-db`: macOS insists on the user's password for that name.
        let keychain = self.path().join("test.keychain-db");
        let keychain = keychain.to_str().unwrap();
        self.security(&["create-keychain", "-p", "test", keychain]);
        self.security(&["default-keychain", "-d", "user", "-s", keychain]);
        self.security(&["list-keychains", "-d", "user", "-s", keychain]);
        let default = self.security(&["default-keychain"]);
        assert!(
            default.contains(self.path().to_str().unwrap()),
            "refusing to write to {default}"
        );
    }
}

#[test]
fn history_commands_work_on_the_stored_file() {
    let home = Home::new();
    let data = home.path().join(".local/share/rwasr");
    let path = data.join("history.jsonl");
    assert_eq!(
        home.stdout(&["history", "path"]),
        format!("{}\n", path.display())
    );
    assert_eq!(home.stdout(&["history"]), "");
    assert!(!home.rwasr(&["history", "show"]).status.success());

    std::fs::create_dir_all(&data).unwrap();
    let line = |id: u32, day: &str, engine: &str, text: &str| {
        format!(
            r#"{{"id":{id},"timestamp":"{day}T08:09:10+08:00","source":"listen","engine":"{engine}","model":"m","language":null,"duration_ms":1,"elapsed_ms":1,"raw_text":"um {text}","text":"{text}","polished":true,"target_app":null}}"#
        )
    };
    let lines = [
        line(1, "2026-01-01", "tinyasr", "one, first"),
        "damaged".into(),
        line(2, "2026-01-02", "cloud", "two"),
        line(3, "2026-01-03", "cloud", "three"),
    ];
    std::fs::write(&path, lines.join("\n")).unwrap();

    assert_eq!(home.stdout(&["history"]).lines().count(), 3);
    let filtered = [
        "history", "list", "--engine", "cloud", "--search", "T", "-n", "1",
    ];
    assert!(home.stdout(&filtered).ends_with("three\n"));
    assert!(home.stdout(&["history", "show"]).contains("\nthree\n"));
    assert!(
        home.stdout(&["history", "show", "1"])
            .contains("\nraw:\num one, first\n")
    );

    let file = home.path().join("out/notes.csv");
    let file_arg = file.to_str().unwrap();
    home.stdout(&["history", "export", "--since", "2026-01-01", "-o", file_arg]);
    let csv = std::fs::read_to_string(&file).unwrap();
    assert!(
        csv.contains(",\"one, first\",\"um one, first\"\r\n"),
        "{csv}"
    );
    let raw = [
        "history", "export", "--format", "txt", "--raw", "--limit", "2",
    ];
    assert_eq!(home.stdout(&raw), "um two\num three\n");

    assert!(!home.rwasr(&["history", "clear"]).status.success());
    home.stdout(&["history", "clear", "--before", "2026-01-03", "--yes"]);
    assert_eq!(home.stdout(&["history"]).lines().count(), 1);
    home.stdout(&["history", "clear", "--yes"]);
    assert_eq!(home.stdout(&["history"]), "");
}

/// Runs rwasr on a terminal of its own, made by `script`.
fn on_a_terminal(home: &Home, vars: &[(&str, &str)], args: &[&str]) -> String {
    let out = home
        .command("/usr/bin/script")
        .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_rwasr")])
        .args(args)
        .env("TERM", "xterm-256color")
        .envs(vars.iter().copied())
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

const FOR_PEOPLE: [&[&str]; 10] = [
    &["polish"],
    &["--help"],
    &["config", "show"],
    &["model", "list"],
    &["cue", "list"],
    &["doctor"],
    &["status"],
    &["service", "status"],
    &["service", "--help"],
    &["config", "nope"],
];

#[test]
fn colors_appear_only_on_a_terminal_that_wants_them() {
    let home = Home::new();
    for args in FOR_PEOPLE {
        let shown = on_a_terminal(&home, &[], args);
        assert!(shown.contains("\x1b[38;5;"), "{args:?}: {shown:?}");
        for var in [("NO_COLOR", "1"), ("CLICOLOR", "0")] {
            let shown = on_a_terminal(&home, &[var], args);
            assert!(!shown.trim().is_empty(), "{args:?}");
            assert!(!shown.contains('\x1b'), "{var:?} {args:?}: {shown:?}");
        }
        let piped = home
            .command(env!("CARGO_BIN_EXE_rwasr"))
            .args(args)
            .env("CLICOLOR_FORCE", "1")
            .output()
            .unwrap();
        for stream in [piped.stdout, piped.stderr] {
            assert!(!stream.contains(&0x1b), "{args:?}");
        }
    }
    for args in [
        &["config", "get", "audio"][..],
        &["config", "get", "audio.cue_volume"],
        &["status", "--json"],
        &["history", "export"],
        &["history", "--json"],
    ] {
        let shown = on_a_terminal(&home, &[], args);
        assert!(!shown.trim().is_empty(), "{args:?}");
        assert!(!shown.contains('\x1b'), "{args:?}: {shown:?}");
    }
}

#[test]
fn cues_are_chosen_and_shown() {
    let home = Home::new();
    home.stdout(&["cue", "set", "start", "pop"]);
    home.stdout(&["cue", "set", "cancel", "OFF"]);
    let shown: toml::Table = home.stdout(&["config", "show"]).parse().unwrap();
    assert_eq!(shown["audio"]["start_cue"].as_str(), Some("Pop"));
    assert_eq!(shown["audio"]["stop_cue"].as_str(), Some("default"));
    assert_eq!(shown["audio"]["cancel_cue"].as_str(), Some("none"));
    let list = home.stdout(&["cue", "list"]);
    let pop = list.lines().find(|l| l.contains("Pop")).unwrap();
    assert!(pop.starts_with('*') && pop.ends_with("start"), "{list}");

    let refused = home.rwasr(&["cue", "set", "stop", "NoSuchSound"]);
    assert!(!refused.status.success());
    let error = String::from_utf8(refused.stderr).unwrap();
    assert!(error.contains("rwasr cue list"), "{error}");
    let garbage = home.path().join("garbage.wav");
    std::fs::write(&garbage, "not audio").unwrap();
    let refused = home.rwasr(&["cue", "set", "stop", garbage.to_str().unwrap()]);
    assert!(!refused.status.success());
    assert_eq!(
        home.stdout(&["config", "get", "audio.stop_cue"]),
        "default\n"
    );
}

/// Only with `--no-start` and an unloaded service: launchd is shared with the user's session.
#[test]
fn autostart_is_on_by_default_and_optional() {
    let home = Home::new();
    let install = |flags: &[&str]| {
        let base = ["service", "install", "--no-start", "--no-sign"];
        home.stdout(&[&base, flags].concat());
        home.stdout(&["service", "autostart", "status"])
    };
    let before = home.stdout(&["service", "autostart", "status"]);
    assert_eq!(before, "autostart: off (not installed)\n");
    assert!(!home.rwasr(&["service", "autostart", "on"]).status.success());
    assert_eq!(install(&[]), "autostart: on\n");
    assert_eq!(install(&["--no-autostart"]), "autostart: off\n");
    let status = home.stdout(&["service", "status"]);
    assert!(status.contains("autostart: off\n"), "{status}");
    let json: serde_json::Value =
        serde_json::from_str(&home.stdout(&["status", "--json"])).unwrap();
    assert_eq!(json["service"]["autostart"], false);
}

#[test]
fn sign_creates_the_certificate_once_and_install_uses_it() {
    let home = Home::new();
    home.create_keychain();

    let bin = home.path().join("rwasr");
    std::fs::copy(env!("CARGO_BIN_EXE_rwasr"), &bin).unwrap();
    let bin_arg = bin.to_str().unwrap();
    let status = || home.stdout(&["sign", "--status", "--bin", bin_arg]);
    let install = |flag: &[&str]| {
        home.stdout(
            &[
                &["service", "install", "--no-start", "--bin", bin_arg],
                flag,
            ]
            .concat(),
        );
    };
    assert!(status().contains("ad-hoc signed"));
    // Without a terminal nobody can agree to a new certificate.
    install(&[]);
    assert!(status().contains("ad-hoc signed"));

    home.stdout(&["sign", "--create-cert", "--bin", bin_arg]);
    let signed = status();
    assert!(
        signed.contains("signed by \"rwasr Local Code Signing\""),
        "{signed}"
    );
    assert!(
        signed.contains("identifier \"io.rwasr.rwasr\" and certificate leaf"),
        "{signed}"
    );
    let ran = home.command(&bin).arg("--version").status().unwrap();
    assert!(ran.success());
    let again = home.rwasr(&["sign", "--bin", bin_arg]);
    assert!(String::from_utf8_lossy(&again.stderr).contains("already signed"));

    std::fs::copy(env!("CARGO_BIN_EXE_rwasr"), &bin).unwrap();
    install(&["--no-sign"]);
    assert!(status().contains("ad-hoc signed"));
    install(&[]);
    assert_eq!(status(), signed);
}

const DEEPSEEK: (&str, &str) = ("DEEPSEEK_API_KEY", "sk-deepseek-secret-1111");
const OPENAI: (&str, &str) = ("OPENAI_API_KEY", "sk-openai-secret-2222");

#[test]
fn polish_is_shown_and_switched() {
    let home = Home::new();
    let enabled = || home.stdout(&["config", "get", "polish.enabled"]);
    let status = home.stdout(&["polish"]);
    assert_eq!(status, home.stdout(&["polish", "status"]));
    assert!(status.starts_with("polish:    off\n"), "{status}");
    assert!(status.contains("api key:   none\n"), "{status}");

    let (_, on) = home.with_env(&[], &["polish", "on"]);
    assert!(on.contains("▸ 1. rwasr polish setup"), "{on}");
    assert_eq!(enabled(), "true\n");
    let (_, on) = home.with_env(&[OPENAI], &["polish", "on"]);
    assert_eq!(on, "polish is already on\n");
    home.stdout(&["polish", "off"]);
    assert_eq!(enabled(), "false\n");
    assert!(!home.rwasr(&["polish", "setup"]).status.success());

    // Looking at keys neither shows them nor turns anything on.
    for args in [&["polish"][..], &["doctor"]] {
        let (out, err) = home.with_env(&[DEEPSEEK], args);
        assert!(out.contains("DEEPSEEK_API_KEY"), "{out}");
        assert!(out.contains("rwasr polish setup"), "{out}");
        assert!(!out.contains(DEEPSEEK.1) && !err.contains(DEEPSEEK.1));
    }
    assert_eq!(enabled(), "false\n");
}

#[test]
fn provider_keys_are_used_only_for_their_own_host() {
    let home = Home::new();
    let key_line = |url: &str, vars: &[(&str, &str)]| {
        home.stdout(&["config", "set", "polish.base_url", url]);
        let (out, _) = home.with_env(vars, &["polish", "status"]);
        let line = out.lines().find(|l| l.starts_with("api key:")).unwrap();
        line.to_owned()
    };
    let both = [DEEPSEEK, OPENAI];
    assert_eq!(
        key_line("https://api.deepseek.com/v1", &both),
        "api key:   sk-****1111 from environment variable DEEPSEEK_API_KEY"
    );
    assert_eq!(
        key_line("https://api.openai.com/v1", &both),
        "api key:   sk-****2222 from environment variable OPENAI_API_KEY"
    );
    let none = "api key:   none";
    assert_eq!(key_line("https://api.openai.com/v1", &[DEEPSEEK]), none);
    assert_eq!(key_line("https://proxy.example/v1", &both), none);
    assert_eq!(key_line("http://localhost:11434/v1", &both), none);
    let own = ("RWASR_POLISH_API_KEY", "sk-own-secret-key-3333");
    assert_eq!(
        key_line("https://proxy.example/v1", &[own]),
        "api key:   sk-****3333 from environment variable RWASR_POLISH_API_KEY"
    );
}

#[test]
fn install_warns_only_about_keys_that_are_needed_from_the_shell() {
    let home = Home::new();
    let install = || {
        let args = ["service", "install", "--no-start", "--no-sign"];
        home.with_env(&[OPENAI], &args).1
    };
    let warning = "OPENAI_API_KEY does not reach the service";
    assert!(!install().contains(warning), "polish is off");
    home.stdout(&["polish", "on"]);
    assert!(install().contains(warning));
    home.stdout(&["config", "set", "polish.api_key", "sk-stored-secret-4444"]);
    assert!(!install().contains(warning), "the stored key is used");
}

#[test]
fn doctor_lists_what_to_do_next_in_order() {
    let home = Home::new();
    home.stdout(&["polish", "on"]);
    let out = home.rwasr(&["doctor"]);
    assert!(!out.status.success());
    let out = String::from_utf8(out.stdout).unwrap();
    let (_, next) = out.split_once("\nNext steps\n").unwrap();
    // The missing model is the only failure, so it comes before the warnings.
    assert!(next.starts_with("▸ 1. rwasr model pull zh "), "{out}");
    let commands: Vec<_> = next
        .lines()
        .map(|l| l.split(". ").nth(1).unwrap().split("  ").next().unwrap())
        .collect();
    assert!(commands.contains(&"rwasr polish setup"), "{out}");
    let distinct: std::collections::HashSet<_> = commands.iter().collect();
    assert_eq!(distinct.len(), commands.len(), "{out}");
}

const ANSWER: &str = r#"
    set timeout 20
    proc answer {question keys} {
        expect {
            -exact $question {}
            timeout { exit 9 }
            eof { exit 8 }
        }
        send $keys
    }
"#;
const FINISH: &str = "expect eof\nexit [lindex [wait] 3]";

#[test]
fn polish_setup_keeps_the_key_of_the_chosen_provider_only() {
    let home = Home::new();
    home.create_keychain();
    let setup = |answers: &str| {
        let script = format!("{ANSWER}\nspawn $env(RWASR) polish setup\n{answers}\n{FINISH}");
        let out = home
            .command("/usr/bin/expect")
            .args(["-c", &script])
            .env("RWASR", env!("CARGO_BIN_EXE_rwasr"))
            .env("TERM", "xterm-256color")
            .envs([DEEPSEEK, OPENAI])
            .output()
            .unwrap();
        let shown = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{shown}");
        assert!(shown.contains("rwasr doctor --check-api"), "{shown}");
        for (_, secret) in [DEEPSEEK, OPENAI] {
            assert!(!shown.contains(secret));
        }
    };
    // Accepts every default: the detected provider, its URL and model, the import, the style.
    setup(
        r#"
        answer "detected: DEEPSEEK_API_KEY, sk-****1111" "\r"
        answer "base_url" "\r"
        answer "model" "\r"
        answer "Import DEEPSEEK_API_KEY" "\r"
        answer "translate-en" "\r"
        "#,
    );

    let status = home.stdout(&["polish"]);
    for line in [
        "polish:    on",
        "base_url:  https://api.deepseek.com/v1",
        "model:     deepseek-chat",
        "api key:   sk-****1111 from macOS Keychain",
    ] {
        assert!(status.contains(line), "{status}");
    }
    let config = std::fs::read_to_string(home.path().join(".config/rwasr/config.toml")).unwrap();
    assert!(!config.contains("api_key"), "{config}");

    // The stored key of the old provider must not win over the variable of the new one.
    setup(
        r#"
        answer "detected: OPENAI_API_KEY, sk-****2222" "\033\[B\r"
        answer "base_url" "\r"
        answer "model" "\r"
        answer "removes the stored key" "\033\[B\r"
        answer "translate-en" "\r"
        "#,
    );
    let status = home.stdout(&["polish"]);
    assert!(status.contains("https://api.openai.com/v1"), "{status}");
    assert!(status.contains("api key:   none"), "{status}");
}

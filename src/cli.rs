use crate::audio::cue::Cue;
use crate::codesign;
use crate::config::EngineKind;
use crate::history::Date;
use crate::theme;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

/// macOS-first, CLI-first voice dictation.
#[derive(Parser)]
#[command(name = "rwave", version, about, styles = theme::HELP)]
pub struct Cli {
    /// More log output on stderr (-v debug, -vv trace). RWAVE_LOG overrides it.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Interactive setup wizard
    Init,
    /// Show or change configuration
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Download and manage local models
    #[command(subcommand)]
    Model(ModelCommand),
    /// List, try and choose the sounds for start, stop and cancel
    #[command(subcommand)]
    Cue(CueCommand),
    /// Show, set up or switch the LLM cleanup of transcripts
    Polish {
        #[command(subcommand)]
        command: Option<PolishCommand>,
    },
    /// Show, set up or switch translation with an extra key while recording
    Translate {
        #[command(subcommand)]
        command: Option<TranslateCommand>,
    },
    /// Transcribe an audio file (WAV, MP3, M4A, FLAC, OGG Vorbis)
    Transcribe(TranscribeArgs),
    /// Record once from the microphone and print the transcript
    Record(RecordArgs),
    /// Dictate anywhere with the global Option hotkey (runs in the foreground)
    Listen(ListenArgs),
    /// Start or stop dictation in the running `listen` or service
    Toggle(ToggleArgs),
    /// Show what the running `listen` or service is doing
    Status {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Run `listen` in the background as a macOS LaunchAgent
    #[command(subcommand)]
    Service(ServiceCommand),
    /// List, search and export past dictations
    #[command(args_conflicts_with_subcommands = true)]
    History {
        #[command(flatten)]
        list: HistoryListArgs,
        #[command(subcommand)]
        command: Option<HistoryCommand>,
    },
    /// Ask for missing macOS permissions and open their System Settings panes
    Permissions(PermissionsArgs),
    /// Sign rwave with a local certificate, so that its permissions survive rebuilds
    Sign(SignArgs),
    /// Check permissions, devices, models and API access
    Doctor {
        /// Also contact the configured cloud ASR and polish endpoints
        #[arg(long)]
        check_api: bool,
    },
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// Print the effective configuration with secrets masked
    Show,
    /// Print one value, e.g. `polish.model`
    Get { key: String },
    /// Set one value, e.g. `polish.enabled true`
    Set {
        /// Store an API key in the macOS Keychain instead of the config file
        #[arg(long)]
        keychain: bool,
        key: String,
        /// Omit for API keys to be prompted without echo
        #[arg(allow_hyphen_values = true)]
        value: Option<String>,
    },
    /// Remove a value so that its default applies
    Unset {
        /// Remove an API key from the macOS Keychain instead of the config file
        #[arg(long)]
        keychain: bool,
        key: String,
    },
    /// Open the config file in $VISUAL or $EDITOR
    Edit,
    /// Print the config file path
    Path,
    /// Replace the config file with defaults (the old file is kept as config.toml.bak)
    Reset {
        /// Do not ask for confirmation
        #[arg(short, long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum ModelCommand {
    /// List known models and whether they are installed
    List,
    /// Download a model, e.g. `zh` or `en-es-it-pt`
    Pull {
        name: String,
        /// Download again even if the files are present
        #[arg(long)]
        force: bool,
    },
    /// Make a model the default
    Use { name: String },
    /// Delete an installed model
    Rm { name: String },
    /// Print the model directory
    Dir,
}

#[derive(Subcommand)]
pub enum CueCommand {
    /// List the available sounds and which cues use them
    List,
    /// Play a sound; without one, the start and stop cues
    Test {
        /// `start`, `stop`, `cancel` or `translate` for the configured cue, else as for `cue set`
        spec: Option<String>,
    },
    /// Choose the sound of a cue
    Set {
        cue: Cue,
        /// `default`, `none`, a macOS system sound such as `Pop`, or an audio file
        spec: String,
    },
}

#[derive(Subcommand)]
pub enum PolishCommand {
    /// Show the settings, the API key in use and provider keys in this shell (the default)
    Status,
    /// Choose provider, API key and style step by step, then turn polish on
    Setup,
    /// Turn polish on
    On,
    /// Turn polish off
    Off,
}

#[derive(Subcommand)]
pub enum TranslateCommand {
    /// Show the settings, the API key in use and provider keys in this shell (the default)
    Status,
    /// Choose language, key and LLM provider step by step, then turn translation on
    Setup,
    /// Make the translate key work while recording
    On,
    /// Turn the translate key off
    Off,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum AutostartAction {
    /// Start the service at every login
    On,
    /// Only start it with `rwave service start`
    Off,
    /// Show the current setting
    Status,
}

#[derive(Args)]
#[group(multiple = false)]
pub struct ToggleArgs {
    /// Start recording; do nothing if already recording
    #[arg(long)]
    pub start: bool,
    /// Stop recording and transcribe; do nothing if not recording
    #[arg(long)]
    pub stop: bool,
    /// Throw the current recording away
    #[arg(long)]
    pub cancel: bool,
    /// Switch translation of the current recording on or off; do nothing if not recording
    #[arg(long)]
    pub translate: bool,
}

#[derive(Subcommand)]
pub enum ServiceCommand {
    /// Install the LaunchAgent, and start it now and at every login
    Install {
        /// Executable to run instead of this one
        #[arg(long)]
        bin: Option<PathBuf>,
        /// Only write the LaunchAgent, without starting it now
        #[arg(long)]
        no_start: bool,
        /// Do not start the service at login
        #[arg(long)]
        no_autostart: bool,
        /// Sign the executable first, creating the local certificate if needed
        #[arg(long)]
        sign: bool,
        /// Leave the executable's signature alone
        #[arg(long, conflicts_with = "sign")]
        no_sign: bool,
    },
    /// Stop the service and remove its LaunchAgent
    Uninstall,
    /// Start the installed service
    Start,
    /// Stop the service until `start`, or the next login with autostart
    Stop,
    /// Choose whether the installed service starts at login
    Autostart { action: AutostartAction },
    /// Stop and start the service, e.g. after a config change
    Restart,
    /// Show the LaunchAgent and the running service
    Status,
    /// Show the service logs
    Logs {
        /// Lines to show from the end of each log
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: u32,
        /// Keep printing new lines
        #[arg(short, long)]
        follow: bool,
    },
}

#[derive(Args)]
pub struct AsrOverrides {
    /// Speech recognition engine
    #[arg(long, value_enum)]
    pub engine: Option<EngineKind>,
    /// Spoken language code, or `auto`
    #[arg(long)]
    pub lang: Option<String>,
    /// Clean up the transcript with the configured LLM
    #[arg(long, overrides_with = "no_polish")]
    pub polish: bool,
    /// Skip LLM polish even if it is enabled in the config
    #[arg(long)]
    pub no_polish: bool,
    /// Translate the transcript with the configured LLM
    #[arg(long)]
    pub translate: bool,
    /// Language to translate to, e.g. `Japanese`, or `auto` for Chinese <-> English. Implies
    /// --translate
    #[arg(long, value_name = "LANGUAGE", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub to: Option<String>,
}

impl AsrOverrides {
    pub fn translates(&self) -> bool {
        self.translate || self.to.is_some()
    }
}

#[derive(Args)]
pub struct TranscribeArgs {
    pub file: PathBuf,
    #[command(flatten)]
    pub asr: AsrOverrides,
    /// Print JSON with language, timings and word list
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct RecordArgs {
    #[command(flatten)]
    pub asr: AsrOverrides,
    /// Also copy the transcript to the clipboard
    #[arg(long)]
    pub copy: bool,
}

#[derive(Args)]
pub struct ListenArgs {
    #[command(flatten)]
    pub asr: AsrOverrides,
    /// Ask for all missing macOS permissions, once per build. The background service always does
    #[arg(long)]
    pub prompt_permissions: bool,
}

#[derive(Subcommand)]
pub enum HistoryCommand {
    /// List entries, the latest last (the default)
    List(HistoryListArgs),
    /// Show one entry with its details
    Show {
        /// The latest entry if omitted
        id: Option<u64>,
    },
    /// Copy the text of an entry to the clipboard
    Copy {
        /// The latest entry if omitted
        id: Option<u64>,
        /// Copy the transcript from before polish
        #[arg(long)]
        raw: bool,
    },
    /// Write entries to a file or stdout
    Export {
        /// Guessed from the output file name if omitted, else json
        #[arg(long, value_enum)]
        format: Option<ExportFormat>,
        /// Output file; stdout if omitted
        #[arg(short, long)]
        output: Option<PathBuf>,
        #[command(flatten)]
        filter: HistoryFilter,
        /// Only the latest N matches
        #[arg(short = 'n', long)]
        limit: Option<usize>,
        /// txt: the transcript from before polish; md: add it. Other formats always have both
        #[arg(long)]
        raw: bool,
    },
    /// Delete entries
    Clear {
        /// Only entries from before this day (YYYY-MM-DD)
        #[arg(long)]
        before: Option<Date>,
        /// Do not ask for confirmation
        #[arg(short, long)]
        yes: bool,
    },
    /// Print the history file path
    Path,
}

#[derive(Args)]
pub struct HistoryFilter {
    /// Only entries that contain this text, in any case
    #[arg(long)]
    pub search: Option<String>,
    /// Only entries from this engine
    #[arg(long, value_enum)]
    pub engine: Option<EngineKind>,
    /// Only entries from this day on (YYYY-MM-DD)
    #[arg(long)]
    pub since: Option<Date>,
}

#[derive(Args)]
pub struct HistoryListArgs {
    /// Only the latest N matches; 0 for all
    #[arg(short = 'n', long, default_value_t = 20)]
    pub limit: usize,
    #[command(flatten)]
    pub filter: HistoryFilter,
    /// Show the transcript from before polish
    #[arg(long)]
    pub raw: bool,
    /// Print JSON with all details
    #[arg(long)]
    pub json: bool,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum ExportFormat {
    Json,
    Jsonl,
    Csv,
    Md,
    Txt,
}

#[derive(Args)]
pub struct PermissionsArgs {
    /// Open the System Settings panes even for permissions that are already allowed
    #[arg(long)]
    pub open: bool,
    /// Set up the background service instead of this terminal. Restarts it if it is installed
    #[arg(long)]
    pub for_service: bool,
    /// Executable of the service, shown in Finder. Implies --for-service, without a restart
    #[arg(long)]
    pub bin: Option<PathBuf>,
}

#[derive(Args)]
pub struct SignArgs {
    /// Executable to sign instead of this one
    #[arg(long)]
    pub bin: Option<PathBuf>,
    /// Create the certificate without asking if it is missing
    #[arg(long, conflicts_with = "status")]
    pub create_cert: bool,
    /// Only show the current signature
    #[arg(long)]
    pub status: bool,
    /// Name of the certificate
    #[arg(long, default_value = codesign::IDENTITY)]
    pub identity: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn history_lists_by_default() {
        let parse = |args: &[&str]| Cli::try_parse_from([&["rwave", "history"], args].concat());
        for args in [&[][..], &["-n", "5", "--search", "x"], &["list", "--json"]] {
            assert!(parse(args).is_ok(), "{args:?}");
        }
        assert!(parse(&["export", "--since", "2026-02-30"]).is_err());
        assert!(parse(&["-n", "5", "path"]).is_err());
    }

    #[test]
    fn toggle_accepts_one_flag_at_most() {
        assert!(Cli::try_parse_from(["rwave", "toggle"]).is_ok());
        assert!(Cli::try_parse_from(["rwave", "toggle", "--start"]).is_ok());
        assert!(Cli::try_parse_from(["rwave", "toggle", "--start", "--stop"]).is_err());
        assert!(Cli::try_parse_from(["rwave", "toggle", "--translate"]).is_ok());
        assert!(Cli::try_parse_from(["rwave", "toggle", "--translate", "--stop"]).is_err());
    }
}

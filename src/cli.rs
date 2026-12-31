use crate::config::EngineKind;
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

/// macOS-first, CLI-first voice dictation.
#[derive(Parser)]
#[command(name = "rwasr", version, about)]
pub struct Cli {
    /// More log output on stderr (-v debug, -vv trace). RWASR_LOG overrides it.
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
}

#[derive(Subcommand)]
pub enum ServiceCommand {
    /// Install the LaunchAgent and start it now and at every login
    Install {
        /// Executable to run instead of this one
        #[arg(long)]
        bin: Option<PathBuf>,
        /// Only write the LaunchAgent; it starts at the next login
        #[arg(long)]
        no_start: bool,
    },
    /// Stop the service and remove its LaunchAgent
    Uninstall,
    /// Start the installed service
    Start,
    /// Stop the service until the next login or `start`
    Stop,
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
    fn toggle_accepts_one_flag_at_most() {
        assert!(Cli::try_parse_from(["rwasr", "toggle"]).is_ok());
        assert!(Cli::try_parse_from(["rwasr", "toggle", "--start"]).is_ok());
        assert!(Cli::try_parse_from(["rwasr", "toggle", "--start", "--stop"]).is_err());
    }
}

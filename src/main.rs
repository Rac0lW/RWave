mod asr;
mod audio;
#[cfg(feature = "sherpa")]
mod bundle;
mod catalog;
mod cli;
mod codesign;
mod commands;
mod config;
mod history;
mod hotkey;
mod http;
mod ipc;
mod paths;
mod pipeline;
mod platform;
mod polish;
mod prompts;
mod providers;
mod recorder;
mod secrets;
mod service;
#[cfg(test)]
mod test_http;
mod theme;

use clap::{ColorChoice, CommandFactory, FromArgMatches};
use theme::Theme;
use tracing_subscriber::EnvFilter;

fn main() -> std::process::ExitCode {
    let command = cli::Cli::command();
    // clap checks the stream it prints to by itself, but would also obey CLICOLOR_FORCE.
    let command = if Theme::stdout().enabled || Theme::stderr().enabled {
        command
    } else {
        command.color(ColorChoice::Never)
    };
    let cli = cli::Cli::from_arg_matches(&command.get_matches()).unwrap_or_else(|e| e.exit());
    let default_level = match cli.verbose {
        0 => "warn,symphonia=error,rwasr=info",
        1 => "info,symphonia=warn,rwasr=debug",
        _ => "debug,rwasr=trace",
    };
    let filter =
        EnvFilter::try_from_env("RWASR_LOG").unwrap_or_else(|_| EnvFilter::new(default_level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(Theme::stderr().enabled)
        .with_target(false)
        .without_time()
        .init();

    match commands::run(cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{} {e:#}", Theme::stderr().err("error:"));
            std::process::ExitCode::FAILURE
        }
    }
}

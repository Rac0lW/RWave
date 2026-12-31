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
mod recorder;
mod secrets;
mod service;
#[cfg(test)]
mod test_http;

use clap::Parser;
use tracing_subscriber::EnvFilter;

fn main() -> std::process::ExitCode {
    let cli = cli::Cli::parse();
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
        .with_target(false)
        .without_time()
        .init();

    match commands::run(cli.command) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            std::process::ExitCode::FAILURE
        }
    }
}

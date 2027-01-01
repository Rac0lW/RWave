use crate::asr::SAMPLE_RATE;
use crate::audio::decode;
use crate::cli::TranscribeArgs;
use crate::config::Config;
use crate::history::{HistorySource, Recorder};
use crate::pipeline::{self, Pipeline};
use anyhow::Result;
use serde_json::json;

pub fn run(args: TranscribeArgs) -> Result<()> {
    let mut config = Config::load()?;
    pipeline::apply_overrides(&mut config, &args.asr);
    let audio = decode::load_16k_mono(&args.file)?;
    let seconds = audio.len() as f32 / SAMPLE_RATE as f32;
    let mut pipeline = Pipeline::new(&config, args.asr.translates())?;
    let outcome = pipeline.run(&audio)?;
    tracing::debug!("{seconds:.1}s of audio took {:.2?}", outcome.elapsed);
    Recorder::new(&config, HistorySource::Transcribe).record(&outcome, audio.len(), None);
    if !args.json {
        println!("{}", outcome.text);
        return Ok(());
    }
    let report = json!({
        "text": outcome.text,
        "raw_text": outcome.raw.text,
        "translated": outcome.translated,
        "language": outcome.raw.language,
        "engine": config.asr.engine,
        "duration_secs": seconds,
        "words": outcome.raw.words,
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

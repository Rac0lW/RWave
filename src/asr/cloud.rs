use super::{AsrEngine, SAMPLE_RATE, Transcript};
use crate::config::CloudConfig;
use crate::http::{self, Api};
use crate::secrets;
use anyhow::{Context, Result};
use reqwest::blocking::multipart::{Form, Part};
use serde::Deserialize;
use std::io::Cursor;
use std::time::Duration;

pub struct CloudAsrEngine {
    api: Api,
    model: String,
    language: Option<String>,
}

#[derive(Deserialize)]
struct Reply {
    text: String,
    language: Option<String>,
}

impl CloudAsrEngine {
    pub fn new(config: &CloudConfig) -> Result<Self> {
        let key = secrets::resolve_for_url(
            &secrets::CLOUD_ASR,
            &config.base_url,
            config.api_key.as_ref(),
        )
        .map(|(key, _)| key);
        let timeout = Duration::from_secs(config.timeout_secs);
        let api = Api::new(&config.base_url, key, timeout).context(
            "cloud ASR (set RWAVE_ASR_API_KEY or run `rwave config set --keychain asr.cloud.api_key`)",
        )?;
        Ok(Self {
            api,
            model: config.model.clone(),
            language: config
                .language
                .clone()
                .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto")),
        })
    }
}

impl AsrEngine for CloudAsrEngine {
    fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        let file = Part::bytes(encode_wav(audio)?)
            .file_name("audio.wav")
            .mime_str("audio/wav")?;
        let mut form = Form::new()
            .part("file", file)
            .text("model", self.model.clone())
            .text("response_format", "json");
        if let Some(language) = &self.language {
            form = form.text("language", language.clone());
        }
        let request = self.api.post("/audio/transcriptions").multipart(form);
        let body = http::send(request).context("cloud ASR")?;
        let reply: Reply = http::parse(&body).context("cloud ASR")?;
        Ok(Transcript {
            text: reply.text.trim().to_owned(),
            language: reply.language.or_else(|| self.language.clone()),
            words: Vec::new(),
        })
    }
}

/// 16 kHz mono f32 to a 16-bit PCM WAV file.
pub fn encode_wav(audio: &[f32]) -> Result<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut out = Cursor::new(Vec::with_capacity(44 + audio.len() * 2));
    let mut writer = hound::WavWriter::new(&mut out, spec)?;
    for sample in audio {
        writer.write_sample((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16)?;
    }
    writer.finalize()?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Secret;
    use crate::test_http::serve_once;

    fn engine(url: &str, language: Option<&str>) -> CloudAsrEngine {
        CloudAsrEngine {
            api: Api::new(url, Some(Secret("test-key".into())), Duration::from_secs(5)).unwrap(),
            model: "whisper-1".into(),
            language: language.map(Into::into),
        }
    }

    #[test]
    fn wav_has_the_right_format_and_clamps() {
        let wav = encode_wav(&[0.0, 0.5, -1.0, 7.0]).unwrap();
        let mut reader = hound::WavReader::new(Cursor::new(wav)).unwrap();
        let spec = reader.spec();
        assert_eq!(
            (spec.channels, spec.sample_rate, spec.bits_per_sample),
            (1, 16_000, 16)
        );
        let samples: Vec<i16> = reader.samples().map(Result::unwrap).collect();
        assert_eq!(samples, [0, 16384, -32767, 32767]);
    }

    #[test]
    fn posts_multipart_and_parses_the_reply() {
        let (url, server) = serve_once("200 OK", r#"{"text":" 你好 world "}"#, Duration::ZERO);
        let t = engine(&url, Some("zh")).transcribe(&[0.0; 160]).unwrap();
        assert_eq!(t.text, "你好 world");
        assert_eq!(t.language.as_deref(), Some("zh"));

        let request = String::from_utf8_lossy(&server.join().unwrap()).into_owned();
        assert!(request.starts_with("POST /v1/audio/transcriptions "));
        assert!(
            request
                .to_lowercase()
                .contains("authorization: bearer test-key")
        );
        for part in [
            "name=\"model\"\r\n\r\nwhisper-1",
            "name=\"language\"\r\n\r\nzh",
            "filename=\"audio.wav\"",
            "RIFF",
        ] {
            assert!(request.contains(part), "missing {part}");
        }
    }

    #[test]
    fn http_errors_quote_the_server() {
        let body = r#"{"error":{"message":"bad key"}}"#;
        let (url, _server) = serve_once("401 Unauthorized", body, Duration::ZERO);
        let e = format!(
            "{:#}",
            engine(&url, None).transcribe(&[0.0; 160]).unwrap_err()
        );
        assert!(e.contains("401") && e.contains("bad key"), "{e}");
    }
}

# rwasr

macOS-first, CLI-first voice dictation & speech-to-text tool written in Rust.

- **Local ASR**: [TinyASR](https://github.com/dkaraush/tinyasr) (pure Rust, Apache-2.0), with planned pluggable support for **SenseVoice-Small** and **Qwen3-ASR-0.6B**
- **Cloud ASR**: OpenAI-compatible `/v1/audio/transcriptions`
- **Optional LLM Polish**: OpenAI-compatible `/v1/chat/completions`
- **Global Hotkey**: Option key hybrid mode (tap to toggle, hold >400ms push-to-talk)
- **Audio UX**: 99% system output ducking with crash-safe recovery + start/stop sound cues
- **Service Mode**: foreground `rwasr listen` + macOS `LaunchAgent` background service

# rwasr

macOS-first, CLI-first voice dictation & speech-to-text tool written in Rust.

- **Local ASR**: [TinyASR](https://github.com/dkaraush/tinyasr) (pure Rust, Apache-2.0), with planned pluggable support for **SenseVoice-Small** and **Qwen3-ASR-0.6B**
- **Cloud ASR**: OpenAI-compatible `/v1/audio/transcriptions`
- **Optional LLM Polish**: OpenAI-compatible `/v1/chat/completions`
- **Global Hotkey**: Option key hybrid mode (tap to toggle, hold >400ms push-to-talk)
- **Audio UX**: 99% system output ducking with crash-safe recovery + start/stop sound cues
- **Service Mode**: foreground `rwasr listen` + macOS `LaunchAgent` background service

## Status

Phase 1 (MVP). `sensevoice` and `qwen3-asr` can be selected in the config but only report that they are coming in Phase 2. The `LaunchAgent` service is not implemented yet either.

## Quick start

Needs macOS on Apple Silicon and a current stable Rust toolchain.

```sh
cargo install --path .
rwasr init                # engine, model download, API keys, hotkey
rwasr doctor              # permissions, devices, models
rwasr listen              # tap right Option to start/stop, or hold it to talk
```

Other entry points:

```sh
rwasr transcribe talk.m4a --json
rwasr record --polish | pbcopy      # transcript on stdout, status on stderr
rwasr model pull en-es-it-pt        # HF_ENDPOINT selects a mirror
rwasr config set polish.enabled true
rwasr config set --keychain polish.api_key
```

macOS grants permissions to the terminal app that runs `rwasr`: Microphone for recording, Input Monitoring for the hotkey, Accessibility for pasting. Without Accessibility the text stays on the clipboard.

## Files

| Path | Content |
| --- | --- |
| `~/.config/rwasr/config.toml` | Configuration |
| `~/.local/share/rwasr/models` | Models |
| `~/.local/state/rwasr` | Volume to restore after a crash, `listen` lock |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_STATE_HOME` are honored.

API keys are looked up in this order: `RWASR_ASR_API_KEY` or `RWASR_POLISH_API_KEY`, then `OPENAI_API_KEY`, then the Keychain, then the config file. If `OPENAI_API_KEY` is set and `base_url` points to another provider, that provider receives the key unless the specific variable is set too.

## Limits

- Ogg Opus files are not supported (Ogg Vorbis is).
- The hotkey tap only listens, so the Escape that cancels a recording also reaches the active app.

## Development

```sh
cargo test                          # unit tests
cargo test -- --include-ignored     # also the tests that need a desktop session and audio output
cargo clippy --all-targets -- -D warnings
```

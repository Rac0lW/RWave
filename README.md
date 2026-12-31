# rwasr

macOS-first, CLI-first voice dictation & speech-to-text tool written in Rust.

- **Local ASR**: [TinyASR](https://github.com/dkaraush/tinyasr) (pure Rust), plus **SenseVoice-Small** and **Qwen3-ASR-0.6B** through [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)
- **Cloud ASR**: OpenAI-compatible `/v1/audio/transcriptions`
- **Optional LLM Polish**: OpenAI-compatible `/v1/chat/completions`
- **Global Hotkey**: Option key hybrid mode (tap to toggle, hold >400ms push-to-talk)
- **Audio UX**: 99% system output ducking with crash-safe recovery + start/stop sound cues
- **Service Mode**: foreground `rwasr listen` or a macOS `LaunchAgent` in the background, both controlled with `rwasr toggle` and `rwasr status`

## Quick start

Needs macOS on Apple Silicon and a current stable Rust toolchain. The build downloads the prebuilt sherpa-onnx library.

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

## Engines

| `asr.engine` | Model | Download | Languages |
| --- | --- | --- | --- |
| `tinyasr` (default) | `zh`, `en-es-it-pt`, … | 30-40 MB each | see `rwasr model list` |
| `sensevoice` | `sensevoice-small` | 163 MB | Chinese, Cantonese, English, Japanese, Korean |
| `qwen3-asr` | `qwen3-asr-0.6b` | 879 MB | many, always detected automatically |
| `cloud` | any OpenAI-compatible API | - | depends on the service |

```sh
rwasr model pull sensevoice-small
rwasr model use sensevoice-small    # also sets asr.engine
```

`sensevoice-small` uses the official multilingual int8 export (`2024-07-17`) with punctuation, ITN, and automatic language detection across zh/en/ja/ko/yue. Both sherpa-onnx models come from GitHub; set `RWASR_GITHUB_MIRROR` (or `GITHUB_PROXY`) to prepend a mirror prefix such as `https://mirror.example/https://github.com/…`.

Optional settings and their defaults:

```toml
[asr.sensevoice]
language = "auto"       # zh, en, ja, ko, yue
use_itn = true          # numbers as digits, punctuation
threads = 4
provider = "cpu"
# model_dir = "~/models/sensevoice"

[asr.qwen3_asr]
threads = 4
provider = "cpu"
# hotwords = "Tokio, TinyASR"
# max_total_len = 512   # prompt, audio and text; the downloaded model allows no more
# max_new_tokens = 200  # text per 20 seconds of audio
# model_dir = "~/models/qwen3-asr"
```

`cargo install --path . --no-default-features` builds without sherpa-onnx, leaving `tinyasr` and `cloud`.

## Background service

```sh
rwasr service install               # start now and at every login
rwasr service status
rwasr service restart               # after changing the config
rwasr service logs -f
rwasr service uninstall
```

`install` writes `~/Library/LaunchAgents/io.rwasr.agent.plist` for the current executable, or the one given with `--bin`. It copies `PATH`, `HOME`, `XDG_*` and `HF_ENDPOINT` into it. API keys from environment variables are not copied, so keep them in the Keychain.

The service needs its own macOS permissions, separate from the terminal's: `install` prints which. Replacing the binary can make macOS forget them.

A running `listen` or service also takes commands from other programs, such as a keyboard launcher:

```sh
rwasr toggle                        # or --start, --stop, --cancel
rwasr status --json
```

They talk over the Unix socket `~/.local/state/rwasr/rwasr.sock`, one JSON object per line: `{"command":"toggle"}` is answered with `{"ok":true,"state":"recording","engine":"tinyasr","pid":123}`. The commands are `status`, `toggle`, `start`, `stop` and `cancel`.

## Permissions

macOS grants permissions to the terminal app that runs `rwasr`: Microphone for recording, Input Monitoring for the hotkey, Accessibility for pasting. Without Accessibility the text stays on the clipboard.

## Files

| Path | Content |
| --- | --- |
| `~/.config/rwasr/config.toml` | Configuration |
| `~/.local/share/rwasr/models` | Models |
| `~/.local/state/rwasr` | Volume to restore after a crash, `listen` lock, control socket, service logs |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_STATE_HOME` are honored.

API keys are looked up in this order: `RWASR_ASR_API_KEY` / `RWASR_POLISH_API_KEY`, then the macOS Keychain, then `config.toml`, and finally `OPENAI_API_KEY` as a fallback. Explicit `rwasr` credentials always take precedence over a global `OPENAI_API_KEY`.

## Limits

- SenseVoice and Qwen3-ASR decode long audio in pieces of up to 20 seconds, cut at pauses, and return no word timings.
- Ogg Opus files are not supported (Ogg Vorbis is).
- The hotkey tap only listens, so the Escape that cancels a recording also reaches the active app.

## Development

```sh
cargo test                          # unit tests
cargo test -- --include-ignored     # also those that need a desktop session, audio output and both sherpa-onnx models
cargo clippy --all-targets -- -D warnings
cargo check --no-default-features   # without sherpa-onnx
```

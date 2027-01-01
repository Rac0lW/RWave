<p align="center">
  <img src="assets/icon.svg" alt="RWave icon" width="128" height="128" />
</p>

<h1 align="center">RWave (<code>rwave</code>)</h1>

<p align="center">
  <strong>Offline-first voice dictation &amp; speech-to-text CLI for macOS, written in Rust.</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-00AFFF.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20Apple%20Silicon-0074E8.svg" alt="macOS Apple Silicon" />
  <img src="https://img.shields.io/badge/rust-2024%20edition-3B639E.svg" alt="Rust 2024" />
</p>

<p align="center">
  <strong>English</strong> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.ja.md">日本語</a>
</p>

---

**RWave** (`rwave`) turns your macOS `Option` key into a fast, private, system-wide voice input tool — no Electron, no heavy GUI, and no cloud account required. Dictate locally with **TinyASR**, **SenseVoice-Small**, or **Qwen3-ASR-0.6B**, or plug in any OpenAI-compatible API for cloud ASR, LLM cleanup, and one-key translation.

## Highlights

- **Local Offline ASR**: [TinyASR](https://github.com/dkaraush/tinyasr) (pure Rust, ~35 MB per language pack), plus **SenseVoice-Small** (multilingual Chinese/English/Cantonese/Japanese/Korean with punctuation & ITN) and **Qwen3-ASR-0.6B** via [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)
- **Cloud ASR**: any OpenAI-compatible `/v1/audio/transcriptions` endpoint
- **Global Option Hotkey**: hybrid mode — tap to toggle recording, or hold (>400 ms) for push-to-talk; `Option + other keys` shortcuts never misfire
- **Clean Audio UX**: 99% system output volume ducking with crash-safe recovery + customizable cue sounds (built-in chime, any macOS system sound, or your own audio file)
- **Safe Paste at Cursor**: saves and restores every clipboard item, avoids clipboard-history clutter, and respects Secure Input / app switches
- **Optional LLM Polish**: OpenAI-compatible `/v1/chat/completions` with safe provider auto-detection (DeepSeek, OpenAI, DashScope/Qwen, Moonshot/Kimi, SiliconFlow, OpenRouter, Groq, Gemini) and macOS Keychain storage
- **Opt-in Hotkey Translation**: tap an extra key (right Shift by default) while recording to translate that dictation into any language, with an audible on/off cue
- **CLI & Background Service**: foreground `rwave listen`, macOS `LaunchAgent` background service with login auto-start, local self-signed code signing (keeps permissions across rebuilds), and Unix socket IPC (`rwave toggle` / `rwave status`)
- **Local History**: every dictation is stored locally in `history.jsonl` with search, copy, and export (`json`, `jsonl`, `csv`, `md`, `txt`)

## Quick start

Requires **macOS on Apple Silicon** and a current stable Rust toolchain (`rustc >= 1.90`). The default build downloads the prebuilt `sherpa-onnx` static library.

```sh
# Install directly from GitHub
cargo install --git https://github.com/Rac0lW/RWave

# Or from a local checkout
git clone https://github.com/Rac0lW/RWave.git && cd RWave
cargo install --path .
```

Then run the guided setup:

```sh
rwave init                # engine, model, hotkey; then optional polish, translation, sounds, login start
rwave permissions         # ask macOS for missing Microphone, Input Monitoring & Accessibility permissions
rwave doctor              # verify permissions, devices, models and next steps
rwave listen              # tap right Option to start/stop, or hold it to talk
```

Other everyday commands:

```sh
rwave transcribe talk.m4a --json
rwave record --polish | pbcopy                        # transcript on stdout, status on stderr
rwave record --translate --to Japanese                # one-off translation
rwave model pull sensevoice-small                     # pull a local model
rwave polish setup                                    # guided LLM cleanup setup
rwave translate setup                                 # guided hotkey translation setup
```

## ASR engines

| `asr.engine` | Model | Download | Languages |
| --- | --- | --- | --- |
| `tinyasr` (default) | `zh`, `en-es-it-pt`, `ja`, `ko`, … | 30–40 MB each | 30+ language packs (`rwave model list`) |
| `sensevoice` | `sensevoice-small` | 163 MB | Chinese, Cantonese, English, Japanese, Korean (mixed speech + punctuation + ITN) |
| `qwen3-asr` | `qwen3-asr-0.6b` | 879 MB | Multilingual with automatic language detection & hotwords |
| `cloud` | any OpenAI-compatible API | — | Depends on the service |

```sh
rwave model pull sensevoice-small
rwave model use sensevoice-small    # also switches asr.engine
```

`sensevoice-small` uses the official multilingual int8 export (`2024-07-17`) with punctuation, ITN, and automatic language detection across `zh`/`en`/`ja`/`ko`/`yue`.

Mirrors for model downloads:
- TinyASR (Hugging Face): `HF_ENDPOINT="https://hf-mirror.com" rwave model pull zh`
- SenseVoice / Qwen3-ASR (GitHub): `RWAVE_GITHUB_MIRROR="https://mirror.example/https://github.com/..." rwave model pull sensevoice-small` (also accepts `GITHUB_PROXY`)

Optional engine settings and defaults:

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

Build without `sherpa-onnx` (pure Rust `tinyasr` + `cloud` only):

```sh
cargo install --path . --no-default-features
```

## Sounds

```sh
rwave cue list                      # default, none, and all macOS system sounds
rwave cue test Pop                  # or start, stop, cancel, translate, or an audio file
rwave cue set start Pop
rwave cue set stop ~/Sounds/done.wav
rwave cue set cancel none
rwave cue set translate Tink        # cue played when toggling translation while recording
```

```toml
[audio]
cue_sounds = true           # false turns all cues off
start_cue = "default"
stop_cue = "default"
cancel_cue = "default"      # also plays when a dictation fails
translate_cue = "default"   # rising chime for on, falling for off; custom sound plays for both
cue_volume = 1.0            # 0.0 to 2.0
```

Audio files can be WAV, AIFF, MP3, M4A, FLAC, or OGG Vorbis. Missing or unreadable files fall back to the built-in chime. Trailing silence is trimmed automatically, and sounds are capped at 3 seconds.

For the translate cue, output volume lifts briefly while the microphone gates out the cue so you hear it clearly without leaking it into the transcript. Choose a short sound (such as `default` or `Tink`), or set `translate_cue = "none"` for zero gap.

## LLM polish

```sh
rwave polish                        # settings, key in use, provider keys detected in this shell
rwave polish setup                  # [1/3] provider, [2/3] API key, [3/3] style
rwave polish off                    # or on
```

`setup` includes presets for these providers (plus any custom OpenAI-compatible API):

| Provider | Environment variable | Used only for |
| --- | --- | --- |
| DeepSeek | `DEEPSEEK_API_KEY` | `api.deepseek.com` |
| OpenAI | `OPENAI_API_KEY` | `api.openai.com` |
| Qwen / DashScope | `DASHSCOPE_API_KEY` | `dashscope.aliyuncs.com`, `dashscope-intl.aliyuncs.com` |
| Moonshot / Kimi | `MOONSHOT_API_KEY` | `api.moonshot.cn`, `api.moonshot.ai` |
| SiliconFlow | `SILICONFLOW_API_KEY` | `api.siliconflow.cn`, `api.siliconflow.com` |
| OpenRouter | `OPENROUTER_API_KEY` | `openrouter.ai` |
| Groq | `GROQ_API_KEY` | `api.groq.com` |
| Google Gemini | `GEMINI_API_KEY` | `generativelanguage.googleapis.com` |

Providers whose variable is set in the current shell are listed first with masked previews, and `setup` offers to import that key into the macOS Keychain so the background service can use it safely. `rwave` only inspects its own process environment — never shell profiles, `.env` files, or other tools' credentials — and never enables polish without your confirmation.

API key lookup order (for both polish and cloud ASR):

1. `RWAVE_POLISH_API_KEY` / `RWAVE_ASR_API_KEY`
2. macOS Keychain
3. `config.toml`
4. The provider's environment variable from the table above — **only** when `base_url` is an `https://` URL on that provider's official host

Custom proxies and local servers never receive third-party provider keys from step 4.

## Translation

Translation is **off by default**. Once enabled, a solo tap of an extra key during any recording (right Shift by default) switches that recording to translation mode; tapping it again switches back off. Each new recording starts as normal dictation.

```sh
rwave translate                     # settings, key in use, provider keys in this shell
rwave translate setup               # [1/4] language, [2/4] key, [3/4] provider, [4/4] API key
rwave translate off                 # or on
rwave toggle --translate            # same as the key, for scripts and launchers
rwave transcribe talk.m4a --translate --to Japanese   # also works with `rwave record`
```

```toml
[translate]
enabled = false
key = "right_shift"           # left_shift, any_shift, right_command, left_command, control, other_option
target_language = "English"   # any language, or "auto" (Chinese <-> English)
# system_prompt = "..."       # replaces the built-in translation prompt
```

The trigger key must be pressed and released alone (works in both tap mode and push-to-talk hold mode; `Shift+A`, `Cmd+Shift+S`, or mouse clicks never trigger it). Translation reuses `[polish]`'s endpoint, model, key, timeout, and glossary even when `polish.enabled = false`. On failure, it falls back to the raw transcript.

Restart the service (`rwave service restart`) after changing settings. Use `rwave doctor --check-api` to test the endpoint and key.

## Background service

```sh
rwave service install               # start now and at every login
rwave service status
rwave service autostart off         # do not start at login; or on, status
rwave service restart               # apply config changes
rwave service logs -f
rwave service uninstall
```

`install` writes `~/Library/LaunchAgents/io.rwave.agent.plist` and copies only harmless variables (`PATH`, `HOME`, `XDG_*`, `HF_ENDPOINT`). Shell API keys are not copied into the plist — store them in the macOS Keychain.

Login auto-start is on by default (`--no-autostart` installs without it; `rwave service autostart on|off|status` changes it anytime).

Update, re-sign, and restart in one step:

```sh
cargo install --path . && rwave service install
```

Control a running `listen` or background service from scripts or keyboard launchers (such as Raycast):

```sh
rwave toggle                        # or --start, --stop, --cancel, --translate
rwave status --json
```

Commands use the Unix socket `~/.local/state/rwave/rwave.sock` (one JSON line per request/reply): `{"command":"toggle"}` → `{"ok":true,"state":"recording","engine":"sensevoice","pid":123}` (plus `"translating":true` while translation is active).

## Permissions & local code signing

macOS grants Microphone, Input Monitoring, and Accessibility permissions per app (your terminal for `rwave listen`, or the `rwave` binary itself for the background service). Without Accessibility, transcripts are placed on the clipboard instead of pasted.

```sh
rwave permissions                   # for this terminal: system dialogs + System Settings
rwave permissions --for-service     # for the background service
rwave permissions --bin <path>      # open Settings panes and reveal this binary in Finder
```

Because macOS ties ad-hoc signed permissions to a single build hash, every `cargo install` would otherwise reset service permissions. `rwave sign` creates a reusable local self-signed certificate (`rwave Local Code Signing`) in your login keychain and signs `io.rwave.rwave` so permissions survive rebuilds:

```sh
rwave sign                          # sign this binary (creates certificate on first run)
rwave sign --status
```

## History

`listen`, `record`, and `transcribe` append every dictation to `history.jsonl` (permissions `0600`) with raw text, final text, timestamp, engine, translation flag, and active app.

```sh
rwave history                       # latest 20 entries, newest last
rwave history list --search tokio --engine sensevoice --since 2026-12-01 -n 0
rwave history show 42               # latest if omitted
rwave history copy 42 --raw         # copy pre-polish / pre-translation transcript
rwave history export -o notes.md    # json, jsonl, csv, md, or txt (stdout without -o)
rwave history clear --before 2026-01-01
```

```toml
[history]
enabled = true
max_entries = 10000     # oldest entries are pruned; 0 keeps everything
```

## Colors & guided CLI

On a terminal, a four-tier blue palette ranks information by attention: ice blue for the active item and next step, sky blue for names and customized values, softer blue for hints, and dim slate for defaults (`# default`).

Numbered lists fade in execution order (`▸ 1.` brightest → `2.` → `3.` → …), matching wizard progress headers (`[2/7]`) and `rwave doctor`'s prioritized `Next steps`. Piped output, `NO_COLOR=1`, and `CLICOLOR=0` always emit plain text.

## Files

| Path | Content |
| --- | --- |
| `~/.config/rwave/config.toml` | Configuration |
| `~/.local/share/rwave/models` | Downloaded ASR models |
| `~/.local/share/rwave/history.jsonl` | Dictation history (`0600`) |
| `~/.local/state/rwave` | Crash-safe ducking state, `listen` lock, control socket, service logs, permission prompt state |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, and `XDG_STATE_HOME` are honored.

## Limits

- SenseVoice and Qwen3-ASR decode long audio in pause-split chunks up to 20 seconds and do not return word timestamps.
- Ogg Opus files are not supported (Ogg Vorbis is).
- The hotkey event tap is listen-only, so `Escape` while cancelling a recording also reaches the active app.

## Development

```sh
cargo test                          # signing is tested in a throwaway keychain
cargo test -- --include-ignored     # also runs desktop, audio output, and sherpa-onnx model tests
cargo clippy --all-targets -- -D warnings
cargo check --no-default-features   # without sherpa-onnx
```

## License

[MIT](LICENSE)

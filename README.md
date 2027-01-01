<p align="center">
  <img src="assets/icon.svg" alt="rwasr icon" width="128" height="128" />
</p>

<h1 align="center">rwasr</h1>

<p align="center">macOS-first, CLI-first voice dictation &amp; speech-to-text tool written in Rust.</p>

- **Local ASR**: [TinyASR](https://github.com/dkaraush/tinyasr) (pure Rust), plus **SenseVoice-Small** and **Qwen3-ASR-0.6B** through [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)
- **Cloud ASR**: OpenAI-compatible `/v1/audio/transcriptions`
- **Optional LLM Polish**: OpenAI-compatible `/v1/chat/completions`
- **Optional Translation**: tap an extra key while recording to get the text in another language; off by default
- **Global Hotkey**: Option key hybrid mode (tap to toggle, hold >400ms push-to-talk)
- **Audio UX**: 99% system output ducking with crash-safe recovery + start/stop sound cues: a built-in chime, any macOS system sound or your own audio file
- **Service Mode**: foreground `rwasr listen` or a macOS `LaunchAgent` in the background, both controlled with `rwasr toggle` and `rwasr status`
- **History**: every dictation is kept locally, searchable and exportable

## Quick start

Needs macOS on Apple Silicon and a current stable Rust toolchain. The build downloads the prebuilt sherpa-onnx library.

```sh
cargo install --path .
rwasr init                # engine, model, hotkey; then optional polish, translation, sounds, login start
rwasr permissions         # ask macOS for what is missing
rwasr doctor              # permissions, devices, models
rwasr listen              # tap right Option to start/stop, or hold it to talk
```

Other entry points:

```sh
rwasr transcribe talk.m4a --json
rwasr record --polish | pbcopy      # transcript on stdout, status on stderr
rwasr model pull en-es-it-pt        # HF_ENDPOINT selects a mirror
rwasr polish setup                  # LLM cleanup: provider, API key, style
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

## Sounds

```sh
rwasr cue list                      # default, none, and the macOS system sounds
rwasr cue test Pop                  # or start, stop, cancel, translate, or an audio file
rwasr cue set start Pop
rwasr cue set stop ~/Sounds/done.wav
rwasr cue set cancel none
rwasr cue set translate Tink        # translation switched while recording
```

```toml
[audio]
cue_sounds = true       # false turns all cues off
start_cue = "default"
stop_cue = "default"
cancel_cue = "default"  # also plays when a dictation fails
translate_cue = "default"  # up for on, down for off; another sound plays for both
cue_volume = 1.0        # 0.0 to 2.0
```

Audio files can be WAV, AIFF, MP3, M4A, FLAC or OGG Vorbis. A file that is missing or unreadable is replaced by the default cue. Recording starts only after the start cue has ended, so a short sound such as `Pop` works best there. Silence at the end of a sound is skipped, and sounds are cut off after 3 seconds.

For the translate cue the output volume comes back for a moment, and the microphone ignores what it hears until the cue has ended. Pause for the cue, and choose a short sound: words spoken over it are lost. With `none`, recording goes on without a gap.

## LLM polish

```sh
rwasr polish                        # settings, key in use, provider keys in this shell
rwasr polish setup                  # [1/3] provider, [2/3] API key, [3/3] style
rwasr polish off                    # or on
```

`setup` knows these services, and takes any other OpenAI-compatible API as a custom one:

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

Providers whose variable is set in the current shell are listed first, and `setup` offers to copy that key into the Keychain, where the background service can read it. rwasr reads only its own process environment, never shell profiles, `.env` files or credentials of other programs. It shows keys masked, and a detected key never turns polish on by itself.

API keys, for polish and for cloud ASR, are looked up in this order:

1. `RWASR_POLISH_API_KEY` or `RWASR_ASR_API_KEY`
2. the macOS Keychain
3. `config.toml`
4. the provider's variable from the table, if `base_url` is an `https://` URL on one of its hosts

A proxy, a local server or any other host never gets a key from step 4. Use one of the first three for those.

## Translation

Translation is off until you turn it on. Then a tap of an extra key during a recording, right Shift by default, switches translation on for that recording, and another tap switches it off again. The next recording starts without it.

```sh
rwasr translate                     # settings, key in use, provider keys in this shell
rwasr translate setup               # [1/4] language, [2/4] key, [3/4] provider, [4/4] API key
rwasr translate off                 # or on
rwasr toggle --translate            # the same as the key, for scripts and launchers
rwasr transcribe talk.m4a --translate --to Japanese   # also for record; no setup but a key
```

```toml
[translate]
enabled = false
key = "right_shift"           # left_shift, any_shift, right_command, left_command, control, other_option
target_language = "English"   # any language, or "auto": Chinese to English, anything else to Chinese
# system_prompt = "..."       # replaces the prompt, and with it target_language
```

The key has to be pressed and released on its own, in tap mode or while you hold Option to talk. `Shift+A`, `Cmd+Shift+S` or a click with the key down do not count. `other_option` is the Option key that does not record, so it cannot work with `hotkey.key = "any_option"`. The [translate cue](#sounds) tells on from off, `listen` prints `translate: on (-> English)`, and `rwasr status` shows `recording [translate]`.

Translation uses the `base_url`, `model`, API key, `timeout_secs` and `glossary` of `[polish]`, but polish itself can stay off. A translated recording is not polished as well. If the request fails, you get the raw transcript. The history keeps both texts and marks the entry as translated.

Restart the service after a change. `rwasr doctor --check-api` tests the endpoint and key.

## Background service

```sh
rwasr service install               # start now and at every login
rwasr service status
rwasr service autostart off         # do not start at login; or on, status
rwasr service restart               # after changing the config
rwasr service logs -f
rwasr service uninstall
```

`install` writes `~/Library/LaunchAgents/io.rwasr.agent.plist` for the current executable, or the one given with `--bin`. It copies `PATH`, `HOME`, `XDG_*` and `HF_ENDPOINT` into it. API keys from environment variables are not copied, so keep them in the Keychain.

Login start is on by default. `rwasr service install --no-autostart` installs without it, and a later `install` without that flag turns it on again. `autostart` changes only this setting of the installed LaunchAgent and reloads it if it is loaded.

The service needs its own macOS permissions, separate from the terminal's. `install` restarts the service, which asks for them itself, then opens the System Settings panes for those still missing and shows the binary in Finder. After an update, sign and restart in one step:

```sh
cargo install --path . && rwasr service install
```

`install` signs the binary if the local certificate from `rwasr sign` exists, and otherwise offers to create it. `--sign` creates it without asking, `--no-sign` skips signing.

A running `listen` or service also takes commands from other programs, such as a keyboard launcher:

```sh
rwasr toggle                        # or --start, --stop, --cancel, --translate
rwasr status --json
```

They talk over the Unix socket `~/.local/state/rwasr/rwasr.sock`, one JSON object per line: `{"command":"toggle"}` is answered with `{"ok":true,"state":"recording","engine":"tinyasr","pid":123}`. The commands are `status`, `toggle`, `start`, `stop`, `cancel` and `translate`. While the current recording is set to be translated, answers also contain `"translating":true`.

## Permissions

macOS grants permissions to the terminal app that runs `rwasr`: Microphone for recording, Input Monitoring for the hotkey, Accessibility for pasting. Without Accessibility the text stays on the clipboard.

```sh
rwasr permissions                   # for this terminal: system dialogs, then System Settings
rwasr permissions --for-service     # for the background service, which is restarted
rwasr permissions --bin <path>      # only open the panes and show this binary in Finder
```

The service opens the system dialogs once per build, so a restart loop does not repeat them. `rwasr listen --prompt-permissions` does the same in the foreground.

### Keeping permissions across rebuilds

macOS recognizes an unsigned or ad-hoc signed program by the hash of one build, so every `cargo install` loses the service's permissions. `rwasr sign` signs the binary with a self-signed certificate instead, and macOS then recognizes `io.rwasr.rwasr` signed by that certificate.

```sh
rwasr sign                          # --bin <path> for another binary, --identity <name> for another certificate
rwasr sign --status
```

The certificate "rwasr Local Code Signing" is created once in the login keychain, valid for 10 years. It is not marked as trusted, because neither `codesign` nor the permissions need that. Permissions given before the first signing have to be given once more. Deleting the certificate and creating a new one also starts over.

## History

`listen`, `record` and `transcribe` add each text to `history.jsonl`, with the raw transcript, time, engine and, for `listen`, the active app.

```sh
rwasr history                       # the latest 20, newest last
rwasr history list --search tokio --engine cloud --since 2026-12-01 -n 0
rwasr history show 42               # the latest without a number
rwasr history copy 42 --raw         # the transcript from before polish
rwasr history export -o notes.md    # json, jsonl, csv, md or txt; stdout without -o
rwasr history clear --before 2026-01-01
```

```toml
[history]
enabled = true
max_entries = 10000     # the oldest are dropped; 0 keeps everything
```

The file is plain text that only your user can read. Turn it off with `rwasr config set history.enabled false`.

## Colors

On a terminal, shades of blue rank what is shown: ice blue for the active choice and what comes next, sky blue for names and values you have changed, a softer blue for hints, and dim slate for defaults. `rwasr config show` marks unchanged values with `# default`.

Numbered lists fade in the order to follow: `▸ 1.` is the brightest and the one to do now, and each later step is a darker blue. The setup wizards number their steps the same way (`[2/7]`), and `rwasr doctor` ends with the commands that fix what it found, failures first.

Piped output has no colors. `NO_COLOR=1` or `CLICOLOR=0` turns them off on a terminal too.

## Files

| Path | Content |
| --- | --- |
| `~/.config/rwasr/config.toml` | Configuration |
| `~/.local/share/rwasr/models` | Models |
| `~/.local/share/rwasr/history.jsonl` | History |
| `~/.local/state/rwasr` | Volume to restore after a crash, `listen` lock, control socket, service logs, which build asked for permissions |

`XDG_CONFIG_HOME`, `XDG_DATA_HOME` and `XDG_STATE_HOME` are honored.

## Limits

- SenseVoice and Qwen3-ASR decode long audio in pieces of up to 20 seconds, cut at pauses, and return no word timings.
- Ogg Opus files are not supported (Ogg Vorbis is).
- The hotkey tap only listens, so the Escape that cancels a recording also reaches the active app.

## Development

```sh
cargo test                          # signing is tested in a throwaway keychain
cargo test -- --include-ignored     # also those that need a desktop session, audio output and both sherpa-onnx models
cargo clippy --all-targets -- -D warnings
cargo check --no-default-features   # without sherpa-onnx
```

## License

[MIT](LICENSE)

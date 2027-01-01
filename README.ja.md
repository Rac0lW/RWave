<p align="center">
  <img src="assets/icon.svg" alt="RWave icon" width="128" height="128" />
</p>

<h1 align="center">RWave (<code>rwave</code>)</h1>

<p align="center">
  <strong>Rust 製・macOS 向けオフライン優先の音声入力 &amp; 音声認識（ASR）CLI ツール。</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-00AFFF.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20Apple%20Silicon-0074E8.svg" alt="macOS Apple Silicon" />
  <img src="https://img.shields.io/badge/rust-2024%20edition-3B639E.svg" alt="Rust 2024" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <strong>日本語</strong>
</p>

---

**RWave**（`rwave`）は、macOS の `Option` キーを軽量・高速・プライベートなシステム全体の音声入力キーに変える Rust 製 CLI ツールです。Electron も重い GUI もクラウドアカウントも不要。ローカルの **TinyASR**、**SenseVoice-Small**（日/中/英/韓/広東語対応）、**Qwen3-ASR-0.6B** でのオフライン認識に加え、OpenAI 互換 API によるクラウド ASR・LLM 推敲・ワンキー翻訳にも対応しています。

## 主な特徴

- **ローカル・オフライン ASR**：純 Rust の [TinyASR](https://github.com/dkaraush/tinyasr)（1 言語パック 30–40 MB）に加え、[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 経由で **SenseVoice-Small**（日本語・中国語・英語・韓国語・広東語 + 句読点・ITN）と **Qwen3-ASR-0.6B** を内蔵
- **クラウド ASR**：OpenAI 互換の `/v1/audio/transcriptions` エンドポイントに対応
- **グローバル Option ホットキー**：短押しで録音トグル、長押し（>400ms）でプッシュ・トゥ・トーク。`Option + 他キー` のショートカットと干渉しません
- **快適なオーディオ体験**：録音中にシステム出力音量を **99% ダッキング**（クラッシュ時も自動復元）+ 効果音（内蔵チャイム、macOS システムサウンド、任意の音声ファイル）
- **安全なカーソル貼り付け**：クリップボード内容を全種別退避・復元し、履歴ツールを汚さず、パスワード入力（Secure Input）やアプリ切替も保護
- **任意の LLM 推敲**：OpenAI 互換 `/v1/chat/completions` に対応。現在シェルの API キー（DeepSeek / OpenAI / DashScope / Moonshot / SiliconFlow / OpenRouter / Groq / Gemini）を安全に検出し、macOS キーチェーンへワンステップで保存可能
- **オプトイン翻訳モード（初期値オフ）**：有効化すると録音中に追加キー（初期値：右 Shift）を単押しするだけでその録音のみ指定言語へ翻訳。オン／オフが音で分かります
- **CLI と常駐サービス**：フォアグラウンドの `rwave listen`、ログイン時自動起動対応の macOS `LaunchAgent`、再ビルド後も権限を保持するローカル自己署名（`rwave sign`）、Unix ソケット IPC（`rwave toggle` / `rwave status`）
- **ローカル履歴**：すべての文字起こしを `history.jsonl` に保存し、検索・コピー・エクスポート（`json` / `jsonl` / `csv` / `md` / `txt`）が可能

## クイックスタート

**Apple Silicon 搭載 macOS** と最新の安定版 Rust ツールチェーン（`rustc >= 1.90`）が必要です。デフォルトビルドではビルド済み `sherpa-onnx` 静的ライブラリを自動取得します。

```sh
# GitHub から直接インストール
cargo install --git https://github.com/Rac0lW/RWave

# またはローカルクローンからビルド
git clone https://github.com/Rac0lW/RWave.git && cd RWave
cargo install --path .
```

対話式セットアップを実行：

```sh
rwave init                # エンジン・モデル・ホットキー、任意で推敲・翻訳・効果音・自動起動を設定
rwave permissions         # マイク / 入力監視 / アクセシビリティ権限を要求しシステム設定を開く
rwave doctor              # 権限・デバイス・モデルを確認し、必要な手順を優先順に表示
rwave listen              # フォアグラウンド実行（右 Option 短押しで開始/停止、長押しで発話）
```

その他のコマンド例：

```sh
rwave transcribe talk.m4a --json                      # 音声ファイルを書き起こし
rwave record --polish | pbcopy                        # 単発録音（結果は stdout、状態は stderr）
rwave record --translate --to English                 # 単発録音＋英語へ翻訳
rwave model pull sensevoice-small                     # ローカルモデルを取得
rwave polish setup                                    # LLM 推敲セットアップ
rwave translate setup                                 # 翻訳ホットキーセットアップ
```

## ASR エンジン

| `asr.engine` | モデル | 容量 | 対応言語・特徴 |
| --- | --- | --- | --- |
| `tinyasr`（初期値） | `ja`, `zh`, `en-es-it-pt`, `ko` … | 各 30–40 MB | 超軽量・高速、30 以上の言語パック（`rwave model list`） |
| `sensevoice` | `sensevoice-small` | 163 MB | 日本語・中国語・広東語・英語・韓国語の混在発話 + 句読点 + ITN |
| `qwen3-asr` | `qwen3-asr-0.6b` | 879 MB | 多言語高精度、自動言語検出、ホットワード指定に対応 |
| `cloud` | 任意の OpenAI 互換 API | — | 利用するサービスに依存 |

```sh
rwave model pull sensevoice-small
rwave model use sensevoice-small    # asr.engine も自動で切替
```

ミラー環境変数：
- TinyASR（Hugging Face）：`HF_ENDPOINT="https://hf-mirror.com" rwave model pull ja`
- SenseVoice / Qwen3-ASR（GitHub）：`RWAVE_GITHUB_MIRROR="https://mirror.example/https://github.com/..." rwave model pull sensevoice-small`（`GITHUB_PROXY` も可）

`sherpa-onnx` なしで純 Rust 構成（`tinyasr` と `cloud` のみ）をビルドする場合：

```sh
cargo install --path . --no-default-features
```

## 効果音

```sh
rwave cue list                      # 内蔵チャイム・無音・macOS システムサウンド一覧
rwave cue test Pop                  # start / stop / cancel / translate や音声ファイルも試聴可
rwave cue set start Pop
rwave cue set stop ~/Sounds/done.wav
rwave cue set cancel none
rwave cue set translate Tink        # 録音中の翻訳切替サウンド
```

```toml
[audio]
cue_sounds = true           # false で全効果音を無効化
start_cue = "default"
stop_cue = "default"
cancel_cue = "default"      # 認識失敗時にも再生
translate_cue = "default"   # 既定はオンで上昇音・オフで下降音
cue_volume = 1.0            # 0.0 〜 2.0
```

WAV / AIFF / MP3 / M4A / FLAC / OGG Vorbis に対応。末尾の無音は自動トリムされ、最大 3 秒でカットされます。翻訳切替サウンド再生時はマイク入力を一時ミュートし出力音量を瞬間復帰させるため、明瞭に聞こえつつ録音へ混入しません。

## LLM 推敲

```sh
rwave polish                        # 現在の設定・使用中のキー・シェル内の検出キーを表示
rwave polish setup                  # [1/3] プロバイダ、[2/3] API キー、[3/3] スタイル
rwave polish off                    # または on
```

`setup` では DeepSeek / OpenAI / DashScope (Qwen) / Moonshot (Kimi) / SiliconFlow / OpenRouter / Groq / Google Gemini のプリセットおよびカスタム OpenAI 互換 API に対応しています。

API キーの解決順（推敲・クラウド ASR 共通）：

1. `RWAVE_POLISH_API_KEY` / `RWAVE_ASR_API_KEY`
2. macOS キーチェーン
3. `config.toml`
4. 各プロバイダの環境変数（`base_url` がその公式 `https://` ホストと一致する場合のみ適用）

プロキシやローカルサーバーに対して別プロバイダの環境変数キーが誤送信されることはありません。他ツールの設定ファイルや `.env` も一切スキャンしません。

## 翻訳モード（オプトイン）

初期状態では**オフ**です。有効化すると、録音中に追加キー（初期値：**右 Shift**）を単独で軽く押すだけでその録音のみ翻訳モードに切り替わります。もう一度押すと解除され、次の録音は通常の文字起こしに戻ります。

```sh
rwave translate                     # 設定とキー状態を確認
rwave translate setup               # [1/4] 言語、[2/4] キー、[3/4] プロバイダ、[4/4] API キー
rwave translate off                 # または on
rwave toggle --translate            # スクリプトやランチャーから切替
rwave transcribe talk.m4a --translate --to Japanese
```

```toml
[translate]
enabled = false
key = "right_shift"           # left_shift, any_shift, right_command, left_command, control, other_option
target_language = "English"   # 任意の言語名、または "auto"（中国語 ⇔ 英語の自動双方向）
# system_prompt = "..."       # カスタム翻訳プロンプト
```

`[polish]` のエンドポイント・モデル・キー・用語集を共有しますが、`polish.enabled = false` のまま単独で動作します。通信失敗時は生の文字起こしにフォールバックします。

## バックグラウンドサービス

```sh
rwave service install               # LaunchAgent を登録し、即時起動＋ログイン時自動起動
rwave service status
rwave service autostart off         # ログイン時自動起動の切替（on / off / status）
rwave service restart               # 設定変更後に再起動
rwave service logs -f
rwave service uninstall
```

Unix ソケット（`~/.local/state/rwave/rwave.sock`）経由で Raycast やスクリプトから制御可能：

```sh
rwave toggle                        # --start / --stop / --cancel / --translate も可
rwave status --json
```

## 権限とローカルコード署名

```sh
rwave permissions                   # ターミナル用権限ダイアログとシステム設定を開く
rwave permissions --for-service     # バックグラウンドサービス用
rwave sign                          # 再ビルド後も権限を維持するローカル自己署名
rwave sign --status
```

## 履歴

```sh
rwave history                       # 最新 20 件を表示
rwave history list --search tokio --engine sensevoice -n 0
rwave history show 42
rwave history copy 42 --raw
rwave history export -o notes.md    # json / jsonl / csv / md / txt
rwave history clear --before 2026-01-01
```

## 開発とテスト

```sh
cargo test
cargo test -- --include-ignored
cargo clippy --all-targets -- -D warnings
cargo check --no-default-features
```

## ライセンス

[MIT](LICENSE)

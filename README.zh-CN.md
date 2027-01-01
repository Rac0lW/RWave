<p align="center">
  <img src="assets/icon.svg" alt="RWave icon" width="128" height="128" />
</p>

<h1 align="center">RWave (<code>rwave</code>)</h1>

<p align="center">
  <strong>用 Rust 编写的 macOS 离线优先语音输入与语音转文字（ASR）命令行工具。</strong>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-00AFFF.svg" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20Apple%20Silicon-0074E8.svg" alt="macOS Apple Silicon" />
  <img src="https://img.shields.io/badge/rust-2024%20edition-3B639E.svg" alt="Rust 2024" />
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <strong>简体中文</strong> ·
  <a href="README.ja.md">日本語</a>
</p>

---

**RWave**（`rwave`）将 macOS 的 `Option` 键变成轻量、私密、全局可用的语音输入快捷键——没有 Electron，没有臃肿界面，无需云端账号即可开箱离线使用。本地支持 **TinyASR**、**SenseVoice-Small**（中英混说自带标点）与 **Qwen3-ASR-0.6B**，也支持接入任意 OpenAI 兼容接口进行云端转写、LLM 润色与按键即时翻译。

## 核心特性

- **多引擎本地离线 ASR**：内置纯 Rust 零依赖 [TinyASR](https://github.com/dkaraush/tinyasr)（每个语种包仅 30–40 MB），以及基于 [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) 的 **SenseVoice-Small**（中/粤/英/日/韩混说 + 标点 + 数字规整 ITN）与 **Qwen3-ASR-0.6B**
- **云端 ASR**：兼容任意 OpenAI `/v1/audio/transcriptions` 接口
- **全局 Option 混合热键**：短按切换开始/停止，长按（>400ms）松手即停；`Option + 方向键/快捷键` 绝不误触
- **细腻的音频体验**：录音时自动将系统输出音量压低 **99%**（带磁盘状态持久化与崩溃自愈恢复）+ 可自定义提示音（内置和弦音、全部 macOS 系统音效或任意本地音频文件）
- **安全自动上屏**：完整保存并恢复所有类型的剪贴板内容，写入瞬态标记避免污染剪贴板历史，检测密码框（Secure Input）与前台切窗保护
- **可选 LLM 润色**：兼容 OpenAI `/v1/chat/completions`，支持安全检测当前 shell 的厂商密钥（DeepSeek、OpenAI、通义 DashScope、Kimi Moonshot、硅基流动、OpenRouter、Groq、Gemini）并一键导入 macOS 钥匙串
- **按需快捷键翻译（默认关闭）**：开启后，在录音过程中单独按一下额外键（默认右 Shift）即可把本次录音切换为翻译并播提示音，支持任意目标语言或中英自动互译
- **CLI 与后台常驻服务**：支持前台 `rwave listen` 与 macOS `LaunchAgent` 后台服务（默认开机自启）、本地自签证书（重编译不掉系统权限）以及 Unix Socket IPC 控制（方便接 Raycast / 快捷指令）
- **本地听写历史**：自动记录每次转写原文与润色/翻译结果，支持搜索、复制与多格式导出（`json` / `jsonl` / `csv` / `md` / `txt`）

## 快速开始

需要 **Apple Silicon Mac** 与最新稳定版 Rust 工具链（`rustc >= 1.90`）。默认构建会自动下载预编译的 `sherpa-onnx` 静态库。

```sh
# 直接从 GitHub 安装
cargo install --git https://github.com/Rac0lW/RWave

# 或从本地克隆构建
git clone https://github.com/Rac0lW/RWave.git && cd RWave
cargo install --path .
```

运行交互式初始化向导：

```sh
rwave init                # 选引擎、下模型、配快捷键，以及可选润色、翻译、音效与开机自启
rwave permissions         # 主动触发 macOS 麦克风 / 输入监控 / 辅助功能授权并打开对应设置页
rwave doctor              # 检查权限、音频设备、模型状态并按顺序给出修复命令
rwave listen              # 前台启动（短按右 Option 切换，或长按说话）
```

其他常用入口：

```sh
rwave transcribe talk.m4a --json                      # 离线转写音频文件
rwave record --polish | pbcopy                        # 单次录音输出到 stdout（状态在 stderr）
rwave record --translate --to Japanese                # 单次录音并翻译为日语
rwave model pull sensevoice-small                     # 拉取本地模型
rwave polish setup                                    # 三步向导配置 LLM 润色
rwave translate setup                                 # 四步向导开启快捷键翻译
```

## ASR 引擎对比

| `asr.engine` | 模型 ID | 下载体积 | 语种与特点 |
| --- | --- | --- | --- |
| `tinyasr`（默认） | `zh`、`en-es-it-pt`、`ja`、`ko` … | 30–40 MB / 包 | 极轻极快，30+ 语种包（`rwave model list` 查看） |
| `sensevoice` | `sensevoice-small` | 163 MB | **日常中英混说首选**：中/粤/英/日/韩自动识别，自带标点与数字规整（ITN） |
| `qwen3-asr` | `qwen3-asr-0.6b` | 879 MB | 多语种高精度，始终自动检测语种，支持自定义热词 |
| `cloud` | 任意 OpenAI 兼容接口 | — | 取决于所选服务商 |

```sh
rwave model pull sensevoice-small
rwave model use sensevoice-small    # 同时自动切换 asr.engine
```

`sensevoice-small` 使用官方多语 int8 导出包（`2024-07-17`），开箱支持标点、ITN 与 `zh`/`en`/`ja`/`ko`/`yue` 自动识别。

模型下载镜像支持：
- TinyASR（Hugging Face）：`HF_ENDPOINT="https://hf-mirror.com" rwave model pull zh`
- SenseVoice / Qwen3-ASR（GitHub）：`RWAVE_GITHUB_MIRROR="https://你的镜像前缀/https://github.com/..." rwave model pull sensevoice-small`（也支持 `GITHUB_PROXY`）

可选引擎参数（默认配置）：

```toml
[asr.sensevoice]
language = "auto"       # zh, en, ja, ko, yue
use_itn = true          # 数字规整与标点
threads = 4
provider = "cpu"
# model_dir = "~/models/sensevoice"

[asr.qwen3_asr]
threads = 4
provider = "cpu"
# hotwords = "Tokio, TinyASR"
# max_total_len = 512   # 提示词+音频+文本总上限
# max_new_tokens = 200  # 每 20 秒音频最大输出 token 数
# model_dir = "~/models/qwen3-asr"
```

如需纯 Rust 零 C++ 依赖构建（只保留 `tinyasr` 和 `cloud`）：

```sh
cargo install --path . --no-default-features
```

## 提示音

```sh
rwave cue list                      # 列出内置音效、静音与全部 macOS 系统音效
rwave cue test Pop                  # 试听系统音效、start/stop/cancel/translate 或音频文件
rwave cue set start Pop
rwave cue set stop ~/Sounds/done.wav
rwave cue set cancel none
rwave cue set translate Tink        # 录音中切换翻译时的提示音
```

```toml
[audio]
cue_sounds = true           # false 关闭全部提示音
start_cue = "default"
stop_cue = "default"
cancel_cue = "default"      # 转写失败时也会播放
translate_cue = "default"   # 默认开启为上行音、关闭为下行音；自定义音效则统一播放
cue_volume = 1.0            # 0.0 到 2.0
```

支持 WAV、AIFF、MP3、M4A、FLAC 与 OGG Vorbis。文件缺失或损坏时自动回退到内置提示音；自动裁切音频尾部静音，最长截断至 3 秒。

播放翻译切换提示音时，会短暂静音麦克风采集并临时恢复输出音量，播完立刻压回 99% 静音并恢复收音，既听得清又不串音。建议搭配短促音效（如 `default` 或 `Tink`），设为 `none` 则无任何采集间隔。

## LLM 润色

```sh
rwave polish                        # 查看润色配置、当前密钥来源及当前 shell 检测到的厂商 Key
rwave polish setup                  # [1/3] 厂商、[2/3] API Key、[3/3] 润色风格
rwave polish off                    # 或 on
```

内置以下厂商预设，也支持任意自定义 OpenAI 兼容 API：

| 厂商 | 环境变量 | 仅允许发送至 |
| --- | --- | --- |
| DeepSeek | `DEEPSEEK_API_KEY` | `api.deepseek.com` |
| OpenAI | `OPENAI_API_KEY` | `api.openai.com` |
| 通义千问 / DashScope | `DASHSCOPE_API_KEY` | `dashscope.aliyuncs.com`, `dashscope-intl.aliyuncs.com` |
| Moonshot / Kimi | `MOONSHOT_API_KEY` | `api.moonshot.cn`, `api.moonshot.ai` |
| 硅基流动 SiliconFlow | `SILICONFLOW_API_KEY` | `api.siliconflow.cn`, `api.siliconflow.com` |
| OpenRouter | `OPENROUTER_API_KEY` | `openrouter.ai` |
| Groq | `GROQ_API_KEY` | `api.groq.com` |
| Google Gemini | `GEMINI_API_KEY` | `generativelanguage.googleapis.com` |

当前 shell 中已配置的厂商会排在最前面并以脱敏形式展示，`setup` 默认支持一键导入 **macOS 钥匙串（Keychain）**，确保后台常驻服务也能稳定读取。`rwave` 只检查自身进程环境变量，绝不扫描 shell 配置文件、`.env` 或其他软件凭据，也不会在未经你确认时自动开启润色。

API Key 查找优先级（润色与云端 ASR 通用）：

1. `RWAVE_POLISH_API_KEY` / `RWAVE_ASR_API_KEY`
2. macOS 钥匙串
3. `config.toml`
4. 上表中对应厂商的环境变量——**仅当** `base_url` 为该厂商官方域名的 `https://` 地址时生效

自定义中转站与本地服务绝不会从第 4 步自动带出其他厂商的密钥。

## 按需快捷键翻译

翻译功能**默认关闭**。主动开启后，在录音过程中单独轻按一下触发键（默认 **右 Shift**）即可将本次录音切换为翻译模式并播提示音；再按一次可切回普通听写。下一次录音会自动回到普通听写模式。

```sh
rwave translate                     # 查看翻译状态、快捷键、目标语言与密钥来源
rwave translate setup               # [1/4] 目标语言、[2/4] 触发键、[3/4] 厂商、[4/4] API Key
rwave translate off                 # 或 on
rwave toggle --translate            # 通过脚本/启动器切换当前录音的翻译状态
rwave transcribe talk.m4a --translate --to Japanese   # 同样支持 `rwave record`
```

```toml
[translate]
enabled = false
key = "right_shift"           # left_shift, any_shift, right_command, left_command, control, other_option
target_language = "English"   # 任意语言，或 "auto"（中英双向自动互译）
# system_prompt = "..."       # 自定义翻译系统提示词（将覆盖 target_language）
```

触发键必须单独按下并松开（同时兼容短按切换与长按说话模式，`Shift+A`、`Cmd+Shift+S` 或鼠标点击不会误触）。翻译直接复用 `[polish]` 的接口地址、模型、密钥、超时与词表，但**无需开启 `polish.enabled`**；请求失败时自动回退原文，绝不丢话。

修改配置后执行 `rwave service restart` 生效，可用 `rwave doctor --check-api` 验证接口连通性。

## 后台常驻服务

```sh
rwave service install               # 安装 LaunchAgent，立即启动并默认开机自启
rwave service status
rwave service autostart off         # 关闭开机自启（或 on / status）
rwave service restart               # 修改配置后重启服务
rwave service logs -f
rwave service uninstall
```

`install` 会写入 `~/Library/LaunchAgents/io.rwave.agent.plist`，仅复制 `PATH`、`HOME`、`XDG_*` 与 `HF_ENDPOINT`，不会把环境变量里的 API Key 写入明文 plist（请存入钥匙串）。

开机自启默认开启（可用 `--no-autostart` 安装，或随时用 `rwave service autostart on|off|status` 切换）。更新后一键重编译、重签名并重启：

```sh
cargo install --path . && rwave service install
```

通过 Unix Socket（`~/.local/state/rwave/rwave.sock`）从其他程序或 Raycast 控制正在运行的服务：

```sh
rwave toggle                        # 或 --start, --stop, --cancel, --translate
rwave status --json
```

协议为每行一条 JSON：`{"command":"toggle"}` 返回 `{"ok":true,"state":"recording","engine":"sensevoice","pid":123}`（处于翻译模式时附带 `"translating":true`）。

## 系统权限与本地自签证书

macOS 会分别为终端 App（前台 `rwave listen`）和 `rwave` 二进制本身（后台服务）管理 **麦克风 / 输入监控 / 辅助功能** 权限。缺少辅助功能权限时，文本会安全保留在剪贴板中而不自动粘贴。

```sh
rwave permissions                   # 为当前终端弹窗授权并逐页打开系统设置
rwave permissions --for-service     # 为后台服务授权
rwave permissions --bin <path>      # 打开设置页并在 Finder 中定位二进制
```

未签名或临时签名的二进制每次重新编译都会导致 macOS 权限失效。`rwave sign` 会在登录钥匙串中创建一张可复用的本地自签证书（`rwave Local Code Signing`）并以固定标识 `io.rwave.rwave` 签名，后续升级重编不再丢权限：

```sh
rwave sign                          # 首次运行自动创建证书并签名
rwave sign --status
```

## 历史记录

`listen`、`record` 与 `transcribe` 会将每次结果追加到 `history.jsonl`（权限 `0600`），保存原始转写、最终文本、时间、引擎、翻译标记与目标应用。

```sh
rwave history                       # 查看最近 20 条（最新在底部）
rwave history list --search tokio --engine sensevoice --since 2026-12-01 -n 0
rwave history show 42               # 省略编号则查看最新一条
rwave history copy 42 --raw         # 复制润色/翻译前的原始转写
rwave history export -o notes.md    # 支持 json / jsonl / csv / md / txt（不加 -o 输出到 stdout）
rwave history clear --before 2026-01-01
```

```toml
[history]
enabled = true
max_entries = 10000     # 超出后自动淘汰最旧记录；0 表示永久保留
```

## 阶梯蓝 CLI 主题

终端输出使用四层明暗蓝色建立视觉优先级：亮冰蓝标示当前焦点与下一步操作，亮天蓝标示名称与已自定义的值，柔和钢蓝用于说明，暗蓝灰用于默认值（`# default`）。

编号步骤列表按执行顺序由亮到暗渐变（`▸ 1.` 最亮 → `2.` → `3.` → …），配合向导步骤头（`[2/7]`）与 `rwave doctor` 末尾按优先级排序的 `Next steps` 行动清单。管道输出、`NO_COLOR=1` 或 `CLICOLOR=0` 会自动切换为纯文本。

## 数据目录

| 路径 | 用途 |
| --- | --- |
| `~/.config/rwave/config.toml` | 配置文件 |
| `~/.local/share/rwave/models` | 已下载的本地 ASR 模型 |
| `~/.local/share/rwave/history.jsonl` | 听写历史（`0600`） |
| `~/.local/state/rwave` | 音量压低崩溃恢复状态、单实例锁、控制 Socket、服务日志与权限提示记录 |

完整遵循 `XDG_CONFIG_HOME`、`XDG_DATA_HOME` 与 `XDG_STATE_HOME`。

## 已知限制

- SenseVoice 与 Qwen3-ASR 对长音频按静音停顿切分为最长 20 秒的片段解码，不返回词级时间戳。
- 暂不支持 Ogg Opus 文件（支持 Ogg Vorbis）。
- 全局热键使用只读事件监听，因此按 `Escape` 取消录音时该按键也会传给当前前台应用。

## 开发与测试

```sh
cargo test                          # 签名测试在隔离临时钥匙串中运行
cargo test -- --include-ignored     # 包含真实桌面、音频设备与 sherpa-onnx 模型测试
cargo clippy --all-targets -- -D warnings
cargo check --no-default-features   # 不含 sherpa-onnx 的纯 Rust 构建检查
```

## 开源协议

[MIT](LICENSE)

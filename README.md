# macos-toolbox

A lightweight, macOS-first Rust CLI monorepo where **one command = one standalone binary**, designed for minimal dependencies and everyday local productivity.

## Tools

### Speech / TTS
| Command | Description |
| --- | --- |
| `apple_tts` | Offline macOS TTS powered by `AVSpeechSynthesizer` with Apple's **Siri Natural** 48kHz neural voices. Auto-routes Chinese & mixed zh/en to Siri Chinese (`Voice 4`), pure English to Siri English (`Voice 4`), and supports direct playback or 48kHz WAV export (`-o`). |
| `qwen-tts` | Streaming text-to-speech via DashScope Qwen TTS SSE API (`ffplay` playback + optional WAV export, auto-splits long text at sentence boundaries). Requires `DASHSCOPE_API_KEY`. |

### Language & Reading
| Command | Description |
| --- | --- |
| `en` / `en_r` / `en_t` / `en_w` / `en_x` | English learning, rewriting, translation, word lookup, and explanation CLI family (supports text and image input). |
| `translate_en` | Quick Chinese/English translation CLI. |
| `is_zh` | Detects whether input text contains Chinese characters (`zh` / `other`). |
| `reader` | Fetches web pages or X/Twitter posts and cleans them into Markdown. |

### macOS System Utilities
| Command | Description |
| --- | --- |
| `list_apps` | Lists running macOS apps grouped cleanly by top-level `.app` bundle. |
| `quit_app` | Gracefully quits macOS apps by name. |
| `list_wifi` | Scans and benchmarks available macOS Wi-Fi networks via CoreWLAN. |
| `max_brightness` | Sets all active macOS displays to maximum brightness via `CoreGraphics` / `DisplayServices`. |
| `jq_viewer` | Interactive JSON viewer helper. |

## Build & Setup

Requires macOS and a Rust toolchain (edition 2024).

```bash
git clone git@github.com:vitoliu93/macos-toolbox.git
cd macos-toolbox
cargo build --release
```

Add `target/release` directly to your `PATH` (for example in `~/.zshrc`):

```bash
export PATH="$HOME/Desktop/Projects/macos-toolbox/target/release:$PATH"
```

## Quick Examples

```bash
# Offline Siri Natural TTS (Chinese, English, or mixed zh+en)
apple_tts "今天我们来聊聊 Rust 的 AVSpeechSynthesizer 吧！"
apple_tts "Hello from macOS Siri Natural TTS."
apple_tts -o out.wav --no-play --speed 1.2 "导出 48kHz WAV 文件"
apple_tts --list-voices --lang zh

# Streaming Qwen TTS
echo "Hello from Qwen TTS" | qwen-tts -o speech.wav
```

## Testing

```bash
cargo test
```

## License

[MIT](LICENSE)

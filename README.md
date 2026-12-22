# Latent

Real-time AI meeting assistant built natively with **Rust** and **[Rune](https://github.com/anomalyco/rune)** (Linux-first, zero Electron/Node/WebView).

## Features

- **Native GPU-rendered UI** powered by `anomalyco/rune` + `rune-kit` (`wgpu` on desktop, `CpuPainter` fallback when no GPU is available)
- **Streaming AI responses** (SSE) for Google Gemini and OpenAI rendered as native selectable GFM **Markdown** with instant **Stop** cancellation (`Esc`)
- **Simultaneous dual-stream Linux audio capture** via PipeWire / PulseAudio (`pactl` + `parec`): capture **System Audio** (`Others`) and **Microphone** (`You`) concurrently with RMS silence gating and configurable chunk interval (`3–15s`)
- **Cloud or local offline STT**: OpenAI Whisper / Gemini inline audio or local `whisper-cli` (`whisper.cpp`) with a GGML model file
- **Screen / slide capture context**: snap the screen (`grim` on Wayland, `scrot` / `gnome-screenshot` / `import` on X11) and attach it to multimodal Gemini or OpenAI vision prompts
- **Meeting context & transcript panel** with speaker tags (`You` / `Others`), manual entry, per-meeting agenda/notes, and automatic sliding-window prompt injection
- **One-click meeting quick actions**: *Suggest a reply*, *What should I ask?*, *Summarize so far*, *Explain last point*, and *Action items*
- **OS Keychain secret storage** via Linux Secret Service (`keyring` crate) with automatic fallback to `0600` `~/.config/com.latent.app/config.json`
- **Persistent local meeting history** (`~/.local/share/com.latent.app/sessions.json`) with auto-titling, deletion, and one-click Markdown export
- **Global shortcut** (`Ctrl+Shift+H` on X11 and via the GlobalShortcuts portal on Wayland), **Always-on-Top** pin preference, and live window **opacity** slider

## Prerequisites (Linux)

- [Rust](https://www.rust-lang.org/) (Edition 2024 / latest stable recommended)
- System libraries (Debian/Ubuntu):

```bash
sudo apt install libdbus-1-dev pulseaudio-utils
```

Optional tools:
- **Screen capture**: `sudo apt install grim` (Wayland) or `sudo apt install scrot` (X11)
- **Offline STT**: install `whisper.cpp` (`whisper-cli` on `PATH`) and download a GGML model (e.g. `ggml-base.en.bin`)

> **Note:** No Node.js, npm, Vite, or WebKit2GTK packages are required.

## Run & Test

```bash
cargo run            # Launch native Rune desktop app
cargo test           # Run unit tests
cargo build --release
```

### Headless UI Verification

Rune includes headless rendering and inspection in debug builds:

```bash
./target/debug/latent --snap empty.png --size 1080x720
./target/debug/latent --scene active --snap active.png --size 1080x720
./target/debug/latent --scene settings --snap settings.png --size 1080x720
./target/debug/latent --scene active --tree
```

## Architecture

- `src/main.rs` — Rune `App` bootstrap, `global_shortcut_named`, `poll` event loop, clean exit
- `src/view.rs` — Native `rune-kit` UI (sidebar, header, streaming Markdown chat, meeting panel, settings modal)
- `src/model.rs` — `LatentState`, background Tokio + Rune `Waker` bridge, demo scenes
- `src/ai.rs` — Gemini & OpenAI SSE streaming, multimodal vision payloads, cloud WAV transcription
- `src/audio_linux.rs` — Dual-stream `pactl`/`parec` capture, WAV encoding, RMS silence gate, local `whisper-cli`
- `src/screen_linux.rs` — Linux screenshot capture (`grim`, `scrot`, `gnome-screenshot`, `import`)
- `src/secrets.rs` — OS keychain (`keyring` Secret Service) with `0600` fallback
- `src/storage.rs` — `config.json` and `sessions.json` persistence under `com.latent.app`

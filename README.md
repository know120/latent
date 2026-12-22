# Latent

Real-time AI meeting assistant built with [Tauri 2](https://v2.tauri.app/), React, and Rust (Linux-first).

## Features

- **Streaming AI responses** (SSE) for Google Gemini and OpenAI with instant **Stop** cancellation (`Esc`)
- **Simultaneous dual-stream Linux audio capture** via PipeWire / PulseAudio (`pactl` + `parec`): capture **System Audio** (`Others`) and **Microphone** (`You`) concurrently with RMS silence gating and configurable chunk interval (`3–15s`)
- **Cloud or local offline STT**: choose between OpenAI Whisper / Gemini inline audio or local `whisper-cli` (`whisper.cpp`) with a GGML model file for zero-API-cost offline transcription
- **Screen / slide capture context**: snap the current screen (`grim` on Wayland, `scrot` / `gnome-screenshot` / `import` on X11) and attach it to multimodal Gemini or OpenAI vision prompts
- **Meeting context & transcript panel** with speaker tags (`You` / `Others`), manual transcript entry, per-meeting agenda/notes, and automatic sliding-window prompt injection
- **One-click meeting quick actions**: *Suggest a reply*, *What should I ask?*, *Summarize so far*, *Explain last point*, and *Action items*
- **OS Keychain secret storage** via Linux Secret Service (`keyring` crate) with automatic fallback to `0600` `~/.config/com.latent.app/config.json` when no keyring daemon is running
- **Persistent local meeting history** with auto-titling, deletion, and one-click Markdown export
- **Overlay-friendly controls**: Always-on-Top pin toggle, window opacity slider, and Wayland/X11 global shortcut status reporting

## Prerequisites (Linux)

- [Rust](https://www.rust-lang.org/) (1.77.2+, latest stable recommended)
- Node.js 18+
- System build & runtime packages (Debian/Ubuntu):

```bash
sudo apt install libwebkit2gtk-4.1-dev libsoup-3.0-dev libssl-dev librsvg2-dev libdbus-1-dev pulseaudio-utils
```

Optional tools:
- **Screen capture**: `sudo apt install grim` (Wayland) or `sudo apt install scrot` (X11)
- **Offline STT**: build/install `whisper.cpp` (`whisper-cli` on `PATH`) and download a GGML model (e.g. `ggml-base.en.bin`)

> **Note:** `pulseaudio-utils` provides `pactl` and `parec` (works with both PulseAudio and PipeWire via `pipewire-pulse`).

## Getting Started

```bash
npm install
npm start
```

The app starts in development mode with hot reload.

## Usage

- **Toggle window**: `Ctrl+Shift+H` (X11; on Wayland, bind a compositor shortcut if the app cannot register a global hotkey)
- **Pin on top**: Click **Pin** in the header
- **Send message**: `Enter` (`Shift+Enter` for a newline)
- **Stop streaming**: Click the stop button or press `Esc`
- **Dual-stream transcript**: Open **Meeting** in the header, select your **System Monitor** (`Others`) and **Microphone** (`You`), then click **Start** on either channel or **Listen Both**
- **Screen / slide context**: Click the camera button in the input bar to attach a screenshot to your next question
- **Export notes**: Click **Export Notes** in the sidebar to copy the meeting transcript, context, and Q&A as Markdown

### API & STT Setup

1. Open **Settings** from the sidebar
2. Choose **Google Gemini** or **OpenAI** and enter your API key (saved to the OS Keychain / Secret Service when available, otherwise `0600` `config.json`)
3. Optionally set a custom model ID, switch **Speech-to-Text Engine** to **Local Offline (`whisper-cli`)**, adjust audio chunk interval, add custom system instructions, or tweak window opacity

## Build

```bash
npm run build      # Frontend production bundle
npm run package    # Native Tauri installer in src-tauri/target/release/bundle/
```

## Notes for Linux Wayland Users

- Wayland restricts apps from claiming global shortcuts (`Ctrl+Shift+H`) directly. Settings shows your detected session type (`x11` / `wayland`), key storage backend, screenshot tool, Whisper binary, and shortcut status.
- For system audio capture, PipeWire users should ensure `pipewire-pulse` is active so `pactl list sources short` exposes `.monitor` sources.

## Tech Stack

- **Desktop framework**: Tauri 2
- **Frontend**: React 19 + Vite 8
- **Backend**: Rust (`reqwest` SSE streaming, `tokio`, `keyring`, `base64`)
- **Linux Audio & Vision**: `pactl` + `parec`, `whisper-cli`, `grim` / `scrot` / `gnome-screenshot` / `import`
- **AI & STT providers**: Google Gemini (chat, vision, inline WAV), OpenAI (chat, vision, Whisper)

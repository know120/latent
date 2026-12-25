# Latent — Blood Edition

A Linux-first, real-time AI meeting assistant rewritten from scratch in **Blood** (`anomalyco/blood`, pre-alpha `v0.0.23`) on branch `feat/blood`.

> **Note:** Blood is pre-alpha. This branch intentionally uses `pkg/tui` (pure Blood, zero C sources, no Vulkan/Clang 19 requirement) for the terminal interface and system `curl` via `std.sys.Process` for HTTPS requests instead of Blood's unaudited `pkg/tls` / `std.crypto` modules.

## Features

- **3-column TUI workspace (`pkg/tui`)**: Meetings sidebar, Assistant chat with 5 quick actions (`1`–`5`), and tabbed Context/Transcript panel (`t` to switch).
- **Multi-provider AI**: Supports **Google Gemini** (`systemInstruction` + `x-goog-api-key` header) and **OpenAI** (`developer` role for `o1`/`o3` reasoning models + `Authorization: Bearer` header).
- **Secret hygiene**: API keys and request bodies are passed to `curl` via private temp files (`0700` directory, `0600` files) and cleaned up immediately with `defer` — never placed in URL query strings or process `argv`.
- **Linux audio & screen helpers**: `pactl list sources short` parsing (separates mics vs. `.monitor` system audio), Whisper silence-marker filtering, 44-byte RIFF/WAVE encoding, PCM speech-energy gating, Wayland/X11 screenshot tool detection (`grim`/`scrot`/`gnome-screenshot`/`import`), and PNG magic validation.
- **XDG persistence**: Stores config at `$XDG_CONFIG_HOME/com.latent.app/config.json` and sessions at `$XDG_DATA_HOME/com.latent.app/sessions.json` with atomic writes and Markdown export (`e` or `latent export`).
- **CLI subcommands**: Run headless queries, quick actions, runtime diagnostics, source listing, or Markdown export directly from the terminal.

## Module Layout

| File | Purpose |
| --- | --- |
| `package.blood` | Package manifest (`tui` dependency, capability grants) |
| `types.blood` | Core types (`Provider`, `SttMode`, `AppConfig`, `MeetingSession`, `QuickAction`, `RuntimeInfo`) |
| `prompt.blood` | Transcript truncation, system prompt composition, history sanitization, Markdown export, Gemini/OpenAI JSON builders & parsers |
| `audio_linux.blood` | `pactl` source parser, Whisper output cleanup, RIFF/WAVE encoder, speech-energy detector, tool probing |
| `screen_linux.blood` | Wayland/X11 screenshot tool selection, PNG magic check, Linux runtime detection |
| `storage.blood` | XDG config/session JSON persistence and Markdown export via `std.sys.Fs` and `std.sys.Env` |
| `ai.blood` | Provider HTTPS client via system `curl` (`std.sys.Process`) and API error parsing |
| `app.blood` | Retained-frame `pkg/tui` workspace, settings modal, shortcuts, and host effect flush |
| `main.blood` | Entrypoint dispatching interactive TUI and CLI subcommands |
| `latent_tests.blood` | Unit tests, `std.sys.MemFs` storage tests, and `tui.TestApp` headless UI tests |

## Getting Started

Install Blood (`v0.0.23+`, Linux `x86-64-v3`, Clang 16+):

```bash
export PATH="$HOME/.blood/bin:$PATH"
blood pkg lock
```

### Verify & Build

```bash
blood test
blood check
blood lint
blood build latent.main -o ./latent-bin
```

### Run

```bash
# Interactive TUI
./latent-bin

# CLI subcommands
./latent-bin help
./latent-bin info
./latent-bin sources
./latent-bin export
./latent-bin ask "Summarize the trade-offs we just discussed"
./latent-bin action reply
```

## Keyboard Shortcuts (TUI)

| Key | Action |
| --- | --- |
| `s` | Open / close Settings modal |
| `n` | Create a new meeting session |
| `t` | Switch Context panel between Transcript and Notes |
| `1`–`5` | Run quick action (`reply`, `ask`, `summarize`, `explain`, `actions`) |
| `e` | Export active meeting as Markdown |
| `c` | Clear active transcript and chat history |
| `Esc` | Close Settings modal |
| `q` | Quit |
| `Tab` / `Enter` | Move focus / activate buttons |

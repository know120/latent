# Latent — Blood Edition

A Linux-first, real-time AI meeting assistant rewritten from scratch in **Blood** (`anomalyco/blood`, pre-alpha `v0.0.23`) on branch `feat/blood`.

> **Note:** Blood is pre-alpha. HTTPS requests intentionally use system `curl` via `std.sys.Process` instead of Blood's unaudited `pkg/tls` / `std.crypto` modules.

## UI Modes

- **Native Desktop Window (`pkg/ui`) — default (`latent` or `latent gui`)**:
  - 3-column GPU-accelerated desktop app (`560 × 360` compact dark translucent theme, left & right panels hidden by default) with **Meetings** sidebar, **Assistant** chat with 5 quick actions + native editable composer (`v.field` with caret, selection, copy/cut/paste, undo/redo), and tabbed **Transcript / Notes** pane.
  - Centered **Settings** modal (`Cmd/Ctrl+S`) for provider switching (Gemini / OpenAI), API key, model ID, system prompt, STT mode, chunk interval, and Linux runtime diagnostics.
  - Shortcuts: `Cmd/Ctrl+S` Settings, `Cmd/Ctrl+N` New meeting, `Cmd/Ctrl+T` Switch Transcript/Notes, `Cmd/Ctrl+E` Export Markdown, `Esc` Close Settings.
- **Terminal UI Fallback (`pkg/tui`) — `latent tui`**:
  - Pure-Blood terminal workspace with zero GPU/C dependencies, responsive `80×24` and `120×30+` layouts, full focused text-box typing/editing/bracketed-paste routing, masked API key input, and Settings modal.

## Platform Requirements for the Native Desktop Window (`pkg/ui`)

| Platform | Needs |
| --- | --- |
| macOS | Xcode Command Line Tools 16.3+ (uses Metal directly) |
| Linux | Clang 19+, a Vulkan driver, `wgpu-native` v29, and dev packages for Wayland, XCB, xkbcommon, FreeType, HarfBuzz, and Fontconfig |
| Windows | Experimental (Win32, Direct3D 12, DirectWrite) |

On Linux without those desktop dev packages installed, `blood test` still runs headless `ui.Scene` / `ui.FakeShell` and `tui.TestApp` tests, and `latent tui` / CLI subcommands run anywhere.

## Module Layout

| File | Purpose |
| --- | --- |
| `workspace.blood` | Workspace root declaring `app` (and temporary `vendor/` packages) |
| `app/package.blood` | Package manifest (`ui` + `tui` dependencies) |
| `app/main.blood` | Entrypoint dispatching native desktop GUI, TUI fallback, and CLI subcommands |
| `app/ui/desktop.blood` | Native Blood `pkg/ui` desktop window (`GuiState`, `GuiMsg`, `desktop_draw`, `desktop_on_live`) |
| `app/ui/app.blood` | Terminal UI fallback (`pkg/tui`) with focused-field key/paste routing and responsive layout |
| `app/core/types.blood` | Core types (`Provider`, `SttMode`, `AppConfig`, `MeetingSession`, `QuickAction`, `RuntimeInfo`) |
| `app/core/prompt.blood` | Transcript truncation, system prompt composition, history sanitization, Markdown export, Gemini/OpenAI JSON builders & parsers |
| `app/core/storage.blood` | XDG config/session JSON persistence and Markdown export via `std.sys.Fs` and `std.sys.Env` |
| `app/core/ai.blood` | Provider HTTPS client via system `curl` (`std.sys.Process`) using private temp files (`0700` dir) for payloads & auth headers |
| `app/platform/audio_linux.blood` | `pactl` source parser, Whisper silence-marker cleanup, RIFF/WAVE encoder, speech-energy detector, tool probing |
| `app/platform/screen_linux.blood` | Wayland/X11 screenshot tool selection, PNG magic check, Linux runtime detection |
| `app/tests/latent_tests.blood` | Unit tests, `std.sys.MemFs` storage tests, `tui.TestApp` tests, and `ui.Scene` headless desktop tests |

## Build & Run

> **Temporary `vendor/` workaround (Blood `v0.0.23`):** Blood `v0.0.23` passes `-fno-gnu-inline-asm` when compiling C sources for external dependencies, which breaks `pkg/ui`'s Linux `UI_LINUX_DEP_LIB(...)` `__asm__(".section .deplibs,...")` macro. Until this is fixed upstream in `anomalyco/blood`, `workspace.blood` points to a locally vendored, patched copy of the `ui`/`tui` dependency closure under `vendor/` (kept out of git). Once addressed in a future Blood release, delete `vendor/` and `workspace.blood`, restore `source: .Blood` (with `allow_callbacks: ["blood_ui_live_relayout_cb"]` and the `tui`/`terminal` grant) in `app/package.blood`, and run `blood pkg lock`.

```bash
export PATH="$HOME/.blood/bin:$PATH"
blood pkg lock
blood check
blood test
blood build latent.main -o ./latent-bin

# On Linux, if wgpu-native v29 is installed in a custom prefix (e.g. ~/.local/wgpu-native),
# pass a Clang wrapper via BLOOD_CC (see vendor/ui/README.md):
BLOOD_CC="$HOME/.local/bin/wgpu-cc" blood build latent.main -o ./latent-bin
BLOOD_CC="$HOME/.local/bin/wgpu-cc" blood test -k latent.

# Native desktop window (default)
./latent-bin

# Terminal UI fallback
./latent-bin tui

# CLI subcommands
./latent-bin help
./latent-bin info
./latent-bin sources
./latent-bin export
./latent-bin ask "Summarize the trade-offs we just discussed"
./latent-bin action reply
```

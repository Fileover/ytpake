# ytpake

Current release: **v1.1.0** · [Download `YouTube.exe` and `launcher.ahk`](https://github.com/Fileover/ytpake/releases/latest)

[![Build](https://github.com/Fileover/ytpake/actions/workflows/build.yml/badge.svg)](https://github.com/Fileover/ytpake/actions/workflows/build.yml)

**ytpake** is a lightweight, YouTube-only desktop application for Windows built on **Rust**, **Tauri 2**, and **Microsoft Edge WebView2** (originally based on [Pake](https://github.com/tw93/Pake)). It provides a multi-tab interface with isolated profiles and native unpacked browser extension support loaded from `.\extensions` beside `YouTube.exe`.

---

## Key Features

- **Multi-Tab Interface (`ui/tabs.html`)**
  - Dedicated WebView2 instance per tab with independent history, scroll position, and media playback.
  - Lazy restoration of background session tabs (`session.json`, written atomically via `.tmp` rename).
  - Window size, position, and maximized state saved inside the profile directory (`window-state.json`), including portable mode.
  - Reopen recently closed tabs with `Ctrl+Shift+T`.
- **Strict YouTube-Only Navigation Policy**
  - Top-level navigation is limited to `youtube.com`, `youtube-nocookie.com`, `youtu.be` and Google sign-in endpoints (`accounts.google.com`, `accounts.google.com.br`, `gds.google.com`, `consent.google.com`).
  - The allowlist lives in one place (`src-tauri/src/app/youtube.rs`) and is shared with injected scripts and the tab strip.
  - `youtube.com/redirect?q=...` links open their external destination directly in the system browser without leaving an orphan tab.
  - Other external links are blocked inside tabs and opened in the default browser (deduplicated, `http`/`https` only).
  - Narrow, separated Tauri IPC capabilities: full commands for the local tab strip (`pake-chrome`), and a minimal command subset without `core:*` permissions for remote YouTube tabs (`pake-tab-*`).
- **Reliable Unpacked Extensions (`.\extensions`)**
  - Synchronizes unpacked extensions with the WebView2 profile **before the initial tab page is created**, via a hidden bootstrap webview and a hard 25-second watchdog timeout so startup never hangs.
  - Keeps mapping by canonical folder path and extension ID (never by display name).
  - Detects on-disk updates by content/mtime fingerprint and runs `Remove` + `AddBrowserExtension` for changed extensions so WebView2 re-indexes MV3 `declarative_net_request` rulesets.
  - Removes stale unpacked extensions (tracked via `extension-sync.json` and profile `Preferences`/`Secure Preferences`), re-enables disabled ones, and never disables extensions for the whole session after a single tab-creation error.
  - Automatically strips `update_url` (so WebView2 does not pull Chrome Web Store updates over local files) and grants YouTube origin access to Manifest V3 options pages so settings open cleanly in an in-page overlay via the top-right gear menu (`Ctrl+Shift+E`).
  - Accepts UTF-8 BOM in manifests and logs skipped/invalid manifests (JSON comments are unsupported and logged) in `%TEMP%\ytpake-trace.log` (capped at 2 MB, rotated to `ytpake-trace.old.log`).
- **Isolated Profiles & Portable Mode**
  - `--profile1` through `--profile99` run separate accounts, cookies, extensions, and tab sessions.
  - Every profile has its own single-instance lock (per-profile app identifier mutex). Launching a second process with the same profile focuses the existing window instead of sharing the WebView2 profile; passing a URL opens it as a tab.
  - Portable mode activates via a `portable` / `portable.txt` file next to `YouTube.exe` or `PAKE_PORTABLE=1`, storing profile data in `.\profileN` next to the executable.
- **Extension Updater Launcher (`launcher.ahk`, AutoHotkey v2)**
  - Downloads and updates unpacked extensions from the Chrome Web Store or direct `.zip`/`.crx` URLs into `.\extensions` and launches `YouTube.exe` (see below).

---

## Extension Updater Launcher (`launcher.ahk`)

Requires **AutoHotkey v2.0+** (tested on v2.0.34) and places `launcher.ahk` next to `YouTube.exe`. It downloads via Windows' bundled `curl.exe`, and unpacks with `7z.exe` when installed, falling back to Windows PowerShell `Expand-Archive`.

**No extensions come pre-installed or pre-selected.** On a fresh install the launcher creates `launcher-config.ini` with only `[settings]` (`profile=1`) and opens with an empty list — you choose exactly which extensions to add via `Add...` (or by editing `launcher-config.ini`). Existing configs with entries are preserved.

```text
YouTube/
├── YouTube.exe
├── launcher.ahk
├── launcher-config.ini      # Created on first run with no default extensions
└── extensions/              # Only extensions you add (or place here manually)
```

### Usage

- **Double-click `launcher.ahk`** to open the GUI:
  - Lists configured extensions with installed version and update status.
  - `Update Checked & Launch`, `Update Checked`, `Update Selected` close running `YouTube.exe` processes from this folder (graceful `WM_CLOSE` with 8s timeout before force-close), download fresh packages, verify `manifest.json`, and swap folders with automatic rollback to the previous copy on failure.
  - `Add...` accepts a Chrome Web Store URL, a 32-character store ID (`a-p`), or a direct `.zip`/`.crx` URL. ZIP archives with a single wrapper folder (common in GitHub releases) are flattened automatically.
  - **Automatic name resolution:** `Detect name` (or leaving Display name blank on `Add`) resolves the real extension name by reading the package `manifest.json` (including `__MSG_...__` names resolved through `_locales/` and `default_locale`). By default, `Add` also downloads and installs immediately so the name and version appear right away. Generic placeholder names (`Extension <id>`) for already-installed extensions are upgraded from `manifest.json` automatically on list refresh.
  - **`Uninstall`:** with confirmation, closes running `YouTube.exe` instances from this folder, deletes the selected extensions' folders under `.\extensions` and removes them from `launcher-config.ini`. When `YouTube.exe` next starts, its profile sync removes those extension IDs from the WebView2 profile (`RemoveBrowserExtension`). Folder names are sanitized against path traversal.
  - Profile selector (`1–99`) controls which profile `Launch` starts.
- **Command-line switches** (no GUI shown):
  - `launcher.ahk /auto` — update all enabled (`enabled=1`) extensions, launch `YouTube.exe`, and exit the launcher. Recommended for a desktop shortcut.
  - `launcher.ahk /update-only` — update enabled extensions only; writes results to `launcher-update.log` and exits with code `0` (all succeeded) or `1` (any failure).

Store packages are downloaded from `https://clients2.google.com/service/update2/crx` (`crx3`) and stripped to a plain ZIP before extraction. By default each store extension is unpacked into `.\extensions\<extension-id>`: keeping the path stable preserves Chromium's path-derived unpacked extension ID across updates. After files are updated, the app's profile sync detects the change and reloads the extension and its DNR rulesets on next start.

---

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+T` | Open a new YouTube tab in foreground |
| `Ctrl+Shift+T` | Reopen the last closed tab |
| `Ctrl+W` / `Ctrl+F4` | Close the active tab |
| `Ctrl+Tab` / `Ctrl+PageDown` | Switch to the next tab |
| `Ctrl+Shift+Tab` / `Ctrl+PageUp` | Switch to the previous tab |
| `Ctrl+1` .. `Ctrl+8` | Jump to tab 1–8 |
| `Ctrl+9` | Jump to the last tab |
| `Alt+Left` / `Alt+Right` | Navigate back / forward in the active tab |
| `Ctrl+R` / `F5` | Reload the active tab |
| `Ctrl+Shift+E` | Open extension settings (menu if multiple extensions have options) |
| `F11` | Toggle full-screen mode (hides tab strip) |
| `Middle-Click` / `Ctrl+Click` | Open a YouTube link in a new background tab |

---

## Directory Layout

### Runtime Layout

```text
YouTube/
├── YouTube.exe
├── portable                  # Optional marker file enabling portable mode
├── launcher.ahk              # Optional AHK v2 extension updater launcher
├── extensions/               # Unpacked Chromium extensions (each with a manifest.json; none bundled)
└── profile1/                 # In .\ next to exe (portable) or %APPDATA%\com.pake.youtube.tabs\
    ├── webview/              # Content WebView2 user data (EBWebView, extension-sync.json)
    ├── chrome-webview/       # Tab strip WebView2 user data (isolated from extensions)
    ├── session.json          # Saved tab session (atomic writes)
    └── window-state.json     # Saved window geometry
```

In non-portable mode, `profile1/` … `profile99/` live under `%APPDATA%\com.pake.youtube.tabs\`. The tab strip and window geometry are stored inside that profile directory as well, never scattered across `%LOCALAPPDATA%` or `%APPDATA%` root files.

### Repository Layout

```text
ytpake/
├── .github/workflows/
│   └── build.yml             # GitHub Actions CI: fmt, clippy, tests, release build, SHA-256
├── launcher.ahk              # AutoHotkey v2 extension updater & launcher
├── LICENSE                   # GPL-3.0 license text
├── src-tauri/
│   ├── capabilities/
│   │   ├── default.json      # Tab strip IPC permissions (local only)
│   │   └── content.json      # Minimal remote-tab IPC permissions (no core:*)
│   ├── png/                  # Application icons
│   ├── src/
│   │   ├── app/
│   │   │   ├── extensions.rs # Discovery, manifest prep, fingerprinted profile sync
│   │   │   ├── mod.rs
│   │   │   ├── profile.rs    # Profile resolution, portable mode, atomic file writes
│   │   │   ├── tabs.rs       # Multi-webview tab manager, IPC commands, session/geometry
│   │   │   └── youtube.rs    # Single source of truth for YouTube/navigation allowlist
│   │   ├── inject/
│   │   │   └── tab_bridge.js # Shortcut, click and fullscreen bridge injected into tabs
│   │   ├── lib.rs
│   │   └── main.rs
│   ├── build.rs
│   ├── Cargo.lock
│   ├── Cargo.toml
│   └── tauri.conf.json
├── ui/
│   └── tabs.html             # Top tab strip UI and extension settings button
└── rust-toolchain.toml
```

---

## Command-Line Arguments & Environment Variables

| Argument / Variable | Description |
| :--- | :--- |
| `--profile<1..99>` (or `--profile N`) | Select an isolated profile slot (defaults to `1`). |
| `--extensions-dir <path>` (or `--extensions-dir=<path>`) | Load unpacked extensions from a custom directory instead of `.\extensions` beside the exe. |
| `YTPAKE_EXTENSIONS_DIR` | Environment variable equivalent of `--extensions-dir` (checked before the CLI flag). |
| `--no-extensions` / `--no-ext` | Disable extension loading for this run. |
| `PAKE_PORTABLE=1` | Enable portable mode without creating a `portable` marker file. |
| `<url>` (non-flag argument) | Open a YouTube URL on startup, or as a new tab if this profile is already running. |

---

## Migration & Security Notes

- **Legacy automatic migrations removed:** earlier builds copied `<profile>\extensions` to `.\extensions` and deleted the source (`adopt_legacy_extensions`), and moved legacy `<base>\webview` / `session.json` (`migrate_legacy`). Both functions have been **removed** — they could delete folders when paths referred to the same directory with different spellings or copy failed. Move any legacy unpacked extension folders manually into `.\extensions` beside `YouTube.exe`.
- **Working-directory fallback restricted:** `.\extensions` / `..\extensions` under the current working directory are only searched in **debug builds** (`cfg(debug_assertions)`). Release builds use `.\extensions` beside `YouTube.exe` (or explicit `--extensions-dir` / `YTPAKE_EXTENSIONS_DIR`), preventing a planted extension folder from being loaded by cwd.
- **Brand / trademark note:** the binary is named `YouTube.exe` for compatibility with existing setups. This project is not affiliated with or endorsed by YouTube / Google.

---

## Building from Source

### Prerequisites

- **OS:** Windows 10 / 11 (x64) with Microsoft Edge WebView2 Runtime installed
- **Rust:** `stable-x86_64-pc-windows-msvc` toolchain (with `clippy` and `rustfmt` components)
- **Visual Studio C++ Build Tools** (Desktop development with C++)

### Local Build

```powershell
# Unit tests
cargo test --manifest-path src-tauri/Cargo.toml --lib --locked

# Lint and format checks (same checks CI runs)
cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --lib --tests --locked -- -D warnings

# Optimized release binary (src-tauri/target/release/YouTube.exe)
cargo build --manifest-path src-tauri/Cargo.toml --release --bin YouTube --locked
```

### GitHub Actions CI

The repository includes a GitHub Actions workflow at [`.github/workflows/build.yml`](.github/workflows/build.yml) that:

1. Runs `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test --lib --locked` on `windows-latest` with minimal (`contents: read`) token permissions.
2. Compiles the stripped, LTO-optimized `YouTube.exe` binary and computes its `SHA-256` file.
3. Uploads `YouTube.exe` and `YouTube.exe.sha256` as the `YouTube-windows-x64` workflow artifact.
4. Publishes `YouTube.exe`, `YouTube.exe.sha256`, and `launcher.ahk` to GitHub Releases via a separate `release` job granted `contents: write` whenever a `v*` / `V*` tag is pushed.

---

## Credits & License

- Based on [Pake](https://github.com/tw93/Pake) by **Tw93** (GPL-3.0), extended with a custom multi-tab, YouTube-only Rust/Tauri shell.
- Licensed under **GPL-3.0-or-later**; see [`LICENSE`](LICENSE).

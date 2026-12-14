<p align="center">
  <img src="assets/logo.png" alt="SelaBar Logo" width="96" />
</p>

<h1 align="center">SelaBar v0.3.3</h1>

<p align="center">
  <strong>Dynamic Island, Dynamic Notch &amp; Desktop AI Companion for Windows (Pure Rust + Direct2D)</strong>
</p>

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest">
    <img src="https://img.shields.io/github/v/release/kyyyyraa/SelaBar?style=flat-square&color=0284c7&label=Release" alt="Latest Release" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0ea5e9?style=flat-square" alt="Platform Windows 10/11" />
  <img src="https://img.shields.io/badge/Built%20with-Rust%20%2B%20Direct2D-ea580c?style=flat-square" alt="Built with Rust + Direct2D" />
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/kyyyyraa/SelaBar?style=flat-square&color=10b981" alt="MIT License" />
  </a>
  <a href="https://sociabuzz.com/kyyyyraa">
    <img src="https://img.shields.io/badge/Support-SociaBuzz-f97316?style=flat-square&logo=buymeacoffee&logoColor=white" alt="Support on SociaBuzz" />
  </a>
</p>

<p align="center">
  🇺🇸 <strong>English</strong> &nbsp;|&nbsp; 🇮🇩 <a href="README.id.md"><strong>Bahasa Indonesia</strong></a>
</p>

<p align="center">
  <img src="assets/preview/hero-desktop.png" alt="SelaBar v0.3.0 Dynamic Island & AI Companion on Windows Desktop" width="860" />
</p>

---

## Launch Film — SelaBar v0.3.0

https://github.com/user-attachments/assets/525fea7c-55de-41cc-aa0b-54871dbd77cb

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest"><strong>⬇ Download SelaBar v0.3.3</strong></a> &nbsp;•&nbsp;
  <a href="https://github.com/kyyyyraa/SelaBar/stargazers"><strong>⭐ Drop a Star on GitHub</strong></a>
</p>

<p align="center">
  <em>If SelaBar makes your Windows workflow cleaner, please consider leaving a ⭐ <strong>Star</strong> — it helps more people discover this project!</em>
</p>

---

**SelaBar** is a lightweight (~14 MB), native Windows Dynamic Island & Dynamic Notch overlay with zero WebView overhead. Forked and evolved from [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) by **Bruh Labs** (`yashsrivasta7a`), SelaBar is built purely with **Rust, Direct2D, and Win32 API** to deliver a local/cloud voice, text, and screen AI assistant, real-time synced music lyrics, smart interactive notifications, a drag-and-drop file shelf, calendar reminders, and 1-click meeting joins directly at the top edge of your screen.

## Feature Showcase (v0.3.0 UI)

| Home Glance & Hover Tab Dock | Closed Dynamic Island + Live Lyrics |
| :---: | :---: |
| <img src="assets/preview/home-glance.png" alt="Dynamic Island Home Glance with Hover Tab Dock" width="420" /> | <img src="assets/preview/closed-lyrics.png" alt="Closed Dynamic Island Idle & Real-Time Lyrics" width="420" /> |
| **Music & Synced Lyrics** | **New Mode Ask: Instant Math, Spotlight & AI** |
| <img src="assets/preview/music-lyrics.png" alt="Music Player & Real-Time Synced Lyrics" width="420" /> | <img src="assets/preview/ask-ai.png" alt="Minimalist Mode Ask with Instant Math, Spotlight Launcher & AI Actions" width="420" /> |
| **Calendar & Smart Meeting Join** | **Clipboard, Files Shelf & Focus Timer** |
| <img src="assets/preview/calendar.png" alt="Calendar & 1-Click Smart Meeting Join for Meet, Teams, and Zoom" width="420" /> | <img src="assets/preview/extras-shelf-focus.png" alt="Clipboard, Files Shelf & Pomodoro Focus Desk" width="420" /> |

<p align="center">
  <strong>Live Voice AI (<code>Ctrl+Alt+V</code>) &amp; Silent Screen AI (<code>Ctrl+Alt+Z</code>)</strong><br />
  <img src="assets/preview/voice-ai.png" alt="Live Voice AI Whisper & Silent Fullscreen Screen AI" width="520" />
</p>

## Key Features

### 1. Borderless Dynamic Island (`#000000`) & Classic Notch
- **Dual Shell Styles**: Switch seamlessly between **Dynamic Island** (borderless pure-black floating pill with balanced proportions) and **Classic Notch** in **Settings**, powered by 60 FPS Direct2D spring physics and ~0% idle CPU usage when collapsed.
- **Hover Tab Dock & 2-Finger Swipe**: In Island mode, navigation icons tuck cleanly away until you hover near the bottom edge (expanding smoothly downward) or swipe with two fingers, paired with clean privacy indicator LEDs.
- **Smart Auto-Shrink (Chromium & Ardia Support)**: Automatically detects Chromium-based browsers (Chrome, Edge, Brave, **Ardia**) so tabs stay unobscured, plus auto-tuck during fullscreen apps and games.
- **6 Integrated Tabs**:
  - **Home (Glance)**: `24h / 12h` live clock, date, media/meeting overview, 3D Cloud mascot, and quick tasks.
  - **Clipboard & Files (Shelf)**: Drag-and-drop temporary file tray alongside quick text & image clipboard history.
  - **Music & Lyrics + Sound Output Switcher**: Windows SMTC media controls, real-time synced lyrics (**LRCLIB**) with adaptive Island width, **Ambient Album Art Glow**, and an instant **Sound Output & Volume** switcher (headphone icon).
  - **Calendar & Google Calendar 2-Way Sync (OAuth 2.0)**: Frameless monthly calendar grid with multi-color event dots, Indonesian National Holidays (`2025–2027`), and click-to-open **Event Detail View** (attendee avatars, location, **Google Maps**, *Open in Google Calendar*, and 1-click **Join Meeting**). Connects directly via Desktop PKCE OAuth (including **Generate & Copy Login Link** for multi-browser setups) with 5-minute background sync and 2-way create/update/delete.
  - **Notifications (+ Right-Click DND)**: Windows notification hub with 1-click **OTP copy**, inline quick replies, and *Do Not Disturb* toggle.
  - **Chat AI (`Alt+C`) — Multi-Session & Context Recovery (`↻ Lanjut`)**: Create and switch independent chat sessions (`+ Baru`, `/new`), abort active runs cleanly (**Stop**), and resume interrupted or rate-limited agent tasks without losing context.

### 2. New Mode Ask (`Ctrl+Alt+C`): Instant Calculator, Translate & Spotlight Launcher
- **Clean Minimalist Layout**: Features the glossy **Cloud** mascot with crisp multiline wrapping, a live Aurora bottom rim, and a dedicated instant **Translate (`文A`)** toggle that appears cleanly before typing.
- **Instant Calculator (`=`) & Non-AI Translate**: Evaluate math expressions ending with `=` (`21 x 70 =` → `1.470`) or translate text directly inside the notch with **↵ Salin / Copy** — zero AI token cost.
- **Spotlight App Launcher**: Type an installed app name (e.g. `chrome`) and launch immediately like macOS Spotlight without invoking the AI pipeline.

### 3. Smart Meeting Join (Google Meet, Microsoft Teams & Zoom)
- Meeting reminders & live notifications pop up right inside the Dynamic Island with a 1-click **Join** button:
  - **Google Meet**: Opens directly as a new browser tab.
  - **Microsoft Teams & Zoom**: Checks for the native desktop app first and automatically falls back to the browser web client if not installed.

### 4. Silent Fullscreen Screen AI (`Ctrl+Alt+Z`), Live Voice AI & Whisper
- **Silent Fullscreen Screen AI (`Ctrl+Alt+Z`)**: Captures the full screen with zero flash/flicker and sends it directly to Chat AI in the background without interrupting active windows.
- **Global Voice & AI Shortcuts**: `Ctrl+Alt+V` (**Live Voice AI**), `Ctrl+Alt+D` (**Direct Dictation to Cursor**), `Ctrl+Alt+C` (**Mode Ask**), and `Esc` (cleanly halts voice & AI overlays).
- **Built-in Whisper Model Downloader & Edge Neural TTS**: Download offline speech recognition runtime & models (**CPU ~190 MB** or **NVIDIA CUDA ~882 MB**) directly into `%APPDATA%\SelaBar\`, paired with natural **Edge Neural TTS** voices and automatic offline Windows TTS fallback.

### 5. Interactive 3D Companion, Multi-Display, Integrations & v0.3.3 Highlights
- **v0.3.3 Polish & New Features**:
  - **Apple Weather Multi-City Cards & Direct Notch Forecast**: Compact borderless weather cluster right beside the live clock — click it to open the **hourly forecast** directly inside the notch, or manage *My Location* and saved cities (with live Open-Meteo city search) under **Settings → Companion → Weather**.
  - **Adaptive Solo Companion Sizing & Short Localized Dates**: Compact solo Focus/Calendar notch widths with zero wasted margin and clean short Indonesian dates (`Min, 13 Des 2026`).
  - **Frameless Shelf, Phone Share & Clean Screenshot Delete**: Redesigned `Clipboard | Files` shelf with frameless image/file items, top-right **Phone** share button (LAN QR transfer), fluid D2D transitions (with legacy Call tab removed), automatic missing-file cleanup, and synchronized screenshot delete/rename across disk, Shelf Files, and Clipboard History.
  - **Multi-Display Support + Follow Cursor**: Pin to any monitor (including negative/offset/mixed-DPI layouts) or follow active cursor monitor live in **Settings → General → System**.
  - **Assistant & Customization Refinements**: Collapsible `SOUL` & `MEMORY` cards, color-coded editable multiline memory entries with static category dots, Routing Priority above provider tabs, **2-Finger Tab Swipe** toggle, and compact minimalist Local Neural TTS scan + folder picker.
- **OpenBot Desktop 2-Way Integration**: Connect directly to **OpenBot** with automatic bot & multi-bot channel detection (authentic Bloub avatars), route SelaBar Chat/Ask to your chosen OpenBot agent, and expose a local **DPAPI-secured MCP Bridge** so OpenBot agents can read and manage SelaBar schedule, todos, shelf files, and notifications.
- **Google Calendar (Gmail OAuth 2.0 · 2-Way Sync)**: Connect from **Settings → Integrations** by clicking the **Gmail / Google Calendar** tile (or **OpenBot** tile) — clean logo-first UI that expands only when clicked, plus a **Generate & Copy Login Link** flow and built-in **AI Onboarding Helper** (just ask SelaBar AI to help connect Google Calendar or OpenBot!).
- **Notch Agent Hooks & Interactive Option Cards**: Individually toggle approval & interactive option-picker hooks for **Claude Code, Codex CLI, OpenCode, Antigravity (`agy`), and ZCode** right inside the notch, plus a dedicated **Assistant** tab for `SOUL.md`, long-term **Memory**, and AI API keys.
- **Official Installer & Auto-Updater**: Install cleanly via `SelaBar-v0.3.3-Setup.exe` (registered in *Windows Settings → Apps*, Start Menu & Desktop shortcuts) with automatic GitHub Releases update checking.

### 6. Multi-Provider AI (Auto-Fallback), Approval Card & Security
- Supports **Google Gemini (AI Studio API Key)**, **OpenAI-Compatible** endpoints, and **Local / Custom Routers** (e.g. Ollama) with automatic provider fallback on errors/rate limits and configurable **Auto / Manual** tool access control.
- API keys, OAuth tokens, and MCP secrets are encrypted per-user with **Windows DPAPI**, alongside anti-SSRF filtering on `web_fetch`, strict read-only shell validation, and local-only named pipes (`reject_remote_clients`) for external **Claude Code / Codex / OpenCode / Antigravity / ZCode Approval Cards**.

---

## Download & Quick Start

1. **Recommended (Installer)**: Download **`SelaBar-v0.3.3-Setup.exe`** from [GitHub Releases](https://github.com/kyyyyraa/SelaBar/releases/latest) and run it — installs to `%LOCALAPPDATA%\Programs\SelaBar`, adds Start Menu & Desktop shortcuts, and registers cleanly under *Windows Settings → Apps*.
2. **Portable Option**: Download **`SelaBar-v0.3.3-win64-portable.zip`** or **`SelaBar.exe`** directly.
3. *(Optional)* Open **Settings → Integrations** and click the **OpenBot** or **Google Calendar** logo to connect 2-way integrations (or ask SelaBar AI *"bantu konek Google Calendar / OpenBot"*).
4. *(Optional)* To enable offline local voice input (Whisper), press `Ctrl+Alt+V`, click **Download**, and choose **CPU (~190 MB)** or **CUDA (~882 MB)**.
5. Open **Settings → Assistant** to configure your Google Gemini API key, OpenAI-compatible endpoint, or local router URL, `SOUL.md`, Memory, and tool access mode (**Auto / Manual**).

## Default Hotkeys

| Shortcut | Action |
| :--- | :--- |
| `Ctrl+Alt+V` | Live Voice AI |
| `Ctrl+Alt+D` | Direct voice dictation into active cursor |
| `Ctrl+Alt+C` | New Mode Ask (Calculator, Spotlight Launcher & AI) |
| `Ctrl+Alt+Z` | Silent fullscreen capture (zero flicker) directly to Chat AI |
| `Alt+C` | Open Chat AI tab |
| `Esc` | Stop AI / Voice or dismiss active popup |

*(All shortcuts can be customized under **Settings → Voice → Global Hotkeys**).*

## Build from Source (Windows)

Prerequisites: Stable Rust toolchain + Windows 10/11 SDK (`rc.exe`).

```powershell
# Run unit tests
cargo test -- --skip resolves_whisper_cuda_and_model_locally

# Build release binary (embeds icon.ico & v0.3.3 metadata)
cargo build --release --bin SelaBar

# Package release artifacts into dist\
powershell -ExecutionPolicy Bypass -File .\scripts\package-release.ps1 -SkipBuild
```

## Credits, Attribution & License

- **Upstream Origin**: SelaBar is a modified and extended fork of [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) (*DeskNotch by Bruh Labs*, [`yashsrivasta7a`](https://github.com/yashsrivasta7a)).
- **Official Fork Permission**: Developed with explicit upstream permission granted in [**Issue #9 — Permission to fork and modify DeskNotch**](https://github.com/yashsrivasta7a/deskNotch/issues/9).
- **License**: Released under the [**MIT License**](LICENSE), retaining the original copyright notice (`Copyright (c) 2026 Devezio`).

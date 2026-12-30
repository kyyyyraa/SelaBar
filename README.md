<p align="center">
  <img src="assets/logo.png" alt="SelaBar Logo" width="96" />
</p>

<h1 align="center">SelaBar v0.4.2</h1>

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
  <img src="assets/preview/hero-desktop.png" alt="SelaBar v0.4.1 Real UI — Dynamic Island & AI Companion on Windows" width="860" />
</p>

---

## Launch Film — SelaBar v0.4.1

https://github.com/user-attachments/assets/88129ae1-26b4-4112-bb5a-5efd43bc534c

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest"><strong>⬇ Download SelaBar v0.4.2</strong></a> &nbsp;•&nbsp;
  <a href="CHANGELOG.md"><strong>📋 Changelog</strong></a> &nbsp;•&nbsp;
  <a href="https://github.com/kyyyyraa/SelaBar/stargazers"><strong>⭐ Drop a Star on GitHub</strong></a>
</p>

<p align="center">
  <em>If SelaBar makes your Windows workflow cleaner, please consider leaving a ⭐ <strong>Star</strong> — it helps more people discover this project!</em>
</p>

---

**SelaBar** is a lightweight (~14 MB), native Windows Dynamic Island & Dynamic Notch overlay with zero WebView overhead. Forked and evolved from [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) by **Bruh Labs** (`yashsrivasta7a`), SelaBar is built purely with **Rust, Direct2D, and Win32 API** to deliver a local/cloud voice, text, and screen AI assistant, real-time synced music lyrics, smart interactive notifications, a drag-and-drop file shelf, calendar reminders, and 1-click meeting joins directly at the top edge of your screen.

## Feature Showcase (Real v0.4.1 UI)

| Home Glance & AI Quota | Closed Dynamic Island + Detached Focus |
| :---: | :---: |
| <img src="assets/preview/home-glance.png" alt="Real SelaBar v0.4.1 Home Glance with weather, music badge and AGY quota" width="420" /> | <img src="assets/preview/closed-lyrics.png" alt="Real SelaBar v0.4.1 Closed Dynamic Island with detached Focus orb" width="420" /> |
| **Music Compact & Full-Bleed HD Lyrics** | **Mode Ask: Instant Calculator & Direct Translate** |
| <img src="assets/preview/music-lyrics.png" alt="Real SelaBar v0.4.1 Music Compact and Full-Bleed HD Lyrics" width="420" /> | <img src="assets/preview/ask-ai.png" alt="Real SelaBar v0.4.1 Mode Ask Calculator and 2-Pane Translate" width="420" /> |
| **Teleprompter + Voice Mode Pill** | **LAN QR Phone Share** |
| <img src="assets/preview/teleprompter.png" alt="Real SelaBar v0.4.1 Teleprompter with floating control pill" width="420" /> | <img src="assets/preview/phone-share.png" alt="Real SelaBar v0.4.1 Phone Share LAN QR" width="420" /> |

<p align="center">
  <strong>Live Voice AI (<code>Ctrl+Alt+V</code>) &amp; Dive Mode</strong><br />
  <img src="assets/preview/voice-ai.png" alt="Real SelaBar v0.4.1 Live Voice AI Listening Bar" width="520" />
</p>

## Key Features

### 1. Borderless Dynamic Island (`#000000`) & Classic Notch
- **Dual Shell Styles**: Switch seamlessly between **Dynamic Island** (borderless pure-black floating pill with balanced proportions) and **Classic Notch** in **Settings**, powered by 60 FPS Direct2D spring physics and ~0% idle CPU usage when collapsed.
- **Hover Tab Dock & 2-Finger Swipe**: In Island mode, navigation icons tuck cleanly away until you hover near the bottom edge (expanding smoothly downward) or swipe with two fingers, paired with clean privacy indicator LEDs.
- **Smart Auto-Shrink (Chromium, Ardia, Phi & Zen)**: Automatically detects Chromium-based browsers (Chrome, Edge, Brave, **Ardia**) plus **Phi** and **Zen** so tabs stay unobscured, alongside auto-tuck during fullscreen apps and games.
- **7 Integrated Tabs**:
  - **Home (Glance)**: `24h / 12h` live clock, date, **volumetric Apple-style weather icons**, media card with enlarged `~112×112` album art & **source app badge**, meeting overview, 3D Cloud mascot, and quick tasks.
  - **Focus & Tasks (Smart Liquid Satellite)**: Keeps the Focus ring inside the Notch/Island when no music is playing. When music plays alongside Focus, the ring **detaches smoothly to the left** with a concave gooey **Direct2D metaball animation** — idle shows remaining minutes, hover stretches snugly to reveal exact `MM:SS`.
  - **Clipboard & Files (Shelf)**: Drag-and-drop temporary file tray, LAN QR **Phone Share** (with animated arrival pill), and quick text & image clipboard history.
  - **Music & Lyrics + Sound Output Switcher**: Windows SMTC controls, **source app badges** (Spotify, YouTube Music, YouTube, Apple Music, SoundCloud, Browser), click-to-expand **full-bleed HD cover art** (`1024px` Lanczos3 + async `800×800` studio cover fetch) blending seamlessly into synced lyrics (**LRCLIB**) via Direct2D linear alpha masking, **Ambient Album Art Glow**, and an instant **Sound Output & Volume** switcher.
  - **Calendar & Google Calendar 2-Way Sync (OAuth 2.0)**: Frameless monthly calendar grid with crisp date cells, multi-color event dots, Indonesian National Holidays (`2025–2027`), and click-to-open **Event Detail View** (attendee avatars, location, **Google Maps**, *Open in Google Calendar*, and 1-click **Join Meeting**). Connects directly via Desktop PKCE OAuth (including **Generate & Copy Login Link** for multi-browser setups) with 5-minute background sync and 2-way create/update/delete.
  - **Chat AI (`Alt+C`) — Multi-Session & Context Recovery (`↻ Lanjut`)**: Liquid-morph session & OpenBot target selector (`+ Baru`, `/new`), clean abort (**Stop**), and interrupted task recovery without losing context.
  - **Teleprompter (NEW in v0.4.0)**: Built-in notch teleprompter right beneath your webcam with top/bottom fade masks, eye-line reading guide, mouse-wheel scrubbing, multiline script editor (auto-saved), and a **floating bottom control pill** (Start/Pause, Rewind, Speed `−`/`+`, Font Size `A-`/`A+`, Edit, and **Voice Mode**). Enable **Voice Mode** to scroll smoothly *only while you speak* (175–3800 Hz bandpass + atomic peak-hold + `680ms` pause hold) and release the mic automatically when paused or closed.
- **Interactive Tutorial & What's New Modal (Updated in v0.4.2)**: Automatically opens on fresh install and after version updates (showing a concise **What's new in v0.4.2** summary slide on updates only) with 7 story-driven animated walkthroughs (notch & tabs, voice chat with auto-close after goodbye, screen tasks & safety approvals, voice browser tab control, music & synced lyrics, Focus & Teleprompter, and Integrations & Settings search), skip anytime (`Skip` / `Esc`), and direct links to the matching Settings section. Reopen anytime under **Settings → General → App Updates → `Tutorial`**.
- **Notifications (+ Right-Click DND)**: Windows notification hub with 1-click **OTP copy**, inline quick replies, update notices, and *Do Not Disturb* toggle.

### 2. New Mode Ask (`Ctrl+Alt+C`): Instant Calculator, Translate & Spotlight Launcher
- **Clean Minimalist Layout**: Features the glossy **Cloud** mascot with crisp multiline wrapping, a live Aurora bottom rim, and a dedicated instant **Translate (`文A`)** toggle that appears cleanly before typing.
- **Instant Calculator (`=`) & Non-AI Translate**: Evaluate math expressions ending with `=` (`21 x 70 =` → `1.470`) or translate text directly inside the notch with **↵ Salin / Copy** — zero AI token cost.
- **Spotlight App Launcher**: Type an installed app name (e.g. `chrome`) and launch immediately like macOS Spotlight without invoking the AI pipeline.

### 3. Smart Meeting Join (Google Meet, Microsoft Teams & Zoom)
- Meeting reminders & live notifications pop up right inside the Dynamic Island with a 1-click **Join** button:
  - **Google Meet**: Opens directly as a new browser tab.
  - **Microsoft Teams & Zoom**: Checks for the native desktop app first and automatically falls back to the browser web client if not installed.

### 4. New AI Modes: Dive Mode, Adaptive Vision + Guide Overlay & Realtime Duplex Live Voice
- **Dive Mode (`Settings → Assistant → Dive`)**: Direct cursor-first desktop automation inspired by DeskDive/Freefall — executes clicks directly with the real OS cursor (no legacy ghost cursor), shows a compact borderless status bubble right beside your cursor, skips long popup answers, and loops continuously for fast hands-free control.
- **Adaptive Vision-First Mode & Guide Overlay**: Default intelligent desktop control powered by a lightweight screen ring-buffer, UIA-Edit-first typing with visual verification, `hover`, and native `maximize`/`minimize`/`restore` actions. Automatically draws **Guide Overlay** annotations on-screen when you ask for explanations.
- **Optional Local Dexter-1 0.8B Grounding**: Built-in DXGI GPU readiness check with optional local model downloader & auto-start for fast offline visual targeting on NVIDIA CUDA GPUs (with automatic cloud/UIA fallback on other GPUs).
- **Realtime Duplex Live Voice & Hybrid Mode (`Settings → Voice`)**: Switch between **Local (Whisper + TTS)** and **Realtime Duplex (Gemini Live API / OpenAI Realtime)** with **Barge-in** interruption, 15s keepalive ping + auto-reconnect, and optional **Hybrid execution** (voice on Gemini Live, desktop actions on your chosen Router/Model).
- **Silent Fullscreen Screen AI (`Ctrl+Alt+Z`)**: Captures the full screen with zero flash/flicker and sends it directly to Chat AI in the background without interrupting active windows.
- **Global Voice & AI Shortcuts**: `Ctrl+Alt+V` (**Live Voice AI**), `Ctrl+Alt+D` (**Direct Dictation to Cursor**), `Ctrl+Alt+C` (**Mode Ask**), and `Esc` (cleanly halts voice & AI overlays).
- **Built-in Whisper Model Downloader & Edge Neural TTS**: Download offline speech recognition runtime & models (**CPU ~190 MB** or **NVIDIA CUDA ~882 MB**) directly into `%APPDATA%\SelaBar\`, paired with natural **Edge Neural TTS** voices and automatic offline Windows TTS fallback.

### 5. Interactive 3D Companion, Multi-Display, Integrations & v0.4.0 Highlights
- **v0.4.0 Highlights** (full notes in [CHANGELOG.md](CHANGELOG.md)):
  - **Teleprompter Tab** right beneath your webcam with a floating bottom control pill and **Voice-Follow Mode** (scrolls only when speaking).
  - **Dive Mode, Adaptive Vision + Guide Overlay, Dexter-1 0.8B** optional grounding, and **Realtime Duplex Live Voice / Hybrid Mode**.
  - **Liquid Focus Satellite** (stays inside when idle; detaches left with a gooey metaball bridge when music plays), **liquid UI animations** (Chat sessions, toggle switches, Settings sidebar & section transitions), and **Settings Search Bar**.
  - **Full-Bleed HD Expanded Music Cover Art** (`1024px` Lanczos3 + async `800×800` studio cover fetch + Direct2D alpha-mask fade into lyrics), **media source badges**, enlarged Home art, and **volumetric Apple-style weather icons**.
  - **Liquid Glass Engine**, borderless Pause/Dive cursor bubbles, restored Calendar grid contrast, animated Phone Share arrival pill, and **Phi/Zen** browser auto-shrink.
- **v0.3.3 Highlights**: Apple Weather multi-city cards & hourly forecast, Multi-Display + Follow Cursor, frameless Shelf + Phone Share (LAN QR), collapsible `SOUL` & `MEMORY` cards, and synchronized screenshot delete/rename.
- **OpenBot Desktop 2-Way Integration**: Connect directly to **OpenBot** with automatic bot & multi-bot channel detection (authentic Bloub avatars), route SelaBar Chat/Ask to your chosen OpenBot agent, and expose a local **DPAPI-secured MCP Bridge** so OpenBot agents can read and manage SelaBar schedule, todos, shelf files, and notifications.
- **Google Calendar (Gmail OAuth 2.0 · 2-Way Sync)**: Connect from **Settings → Integrations** by clicking the **Gmail / Google Calendar** tile (or **OpenBot** tile) — clean logo-first UI that expands only when clicked, plus a **Generate & Copy Login Link** flow and built-in **AI Onboarding Helper**.
- **Notch Agent Hooks & Interactive Option Cards**: Individually toggle approval & interactive option-picker hooks for **Claude Code, Codex CLI, OpenCode, Antigravity (`agy`), and ZCode** right inside the notch, plus a dedicated **Assistant** tab for `SOUL.md`, long-term **Memory**, and AI API keys.
- **Official Installer & Signed In-App Auto-Updater**: Install cleanly via `SelaBar-v0.4.2-Setup.exe` (registered in *Windows Settings → Apps*, Start Menu & Desktop shortcuts) with automatic startup & 6-hourly GitHub Releases update notifications and signature-verified installer updates in **Settings → General**.

### 6. Multi-Provider AI (Auto-Fallback), Approval Card & Security
- Supports **Google Gemini (AI Studio API Key)**, **OpenAI-Compatible** endpoints, and **Local / Custom Routers** (e.g. Ollama) with automatic provider fallback on errors/rate limits and configurable **Auto / Manual** tool access control.
- API keys, OAuth tokens, and MCP secrets are encrypted per-user with **Windows DPAPI**, alongside anti-SSRF filtering on `web_fetch`, strict read-only shell validation, and local-only named pipes (`reject_remote_clients`) for external **Claude Code / Codex / OpenCode / Antigravity / ZCode Approval Cards**.

---

## Download & Quick Start

1. **Recommended (Installer)**: Download **`SelaBar-v0.4.2-Setup.exe`** from [GitHub Releases](https://github.com/kyyyyraa/SelaBar/releases/latest) and run it — installs to `%LOCALAPPDATA%\Programs\SelaBar`, adds Start Menu & Desktop shortcuts, and registers cleanly under *Windows Settings → Apps*.
2. **Portable Option**: Download **`SelaBar-v0.4.2-win64-portable.zip`** or **`SelaBar.exe`** directly.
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

# Build release binary (embeds icon.ico & v0.4.2 metadata)
cargo build --release --bin SelaBar

# Package release artifacts into dist\
powershell -ExecutionPolicy Bypass -File .\scripts\package-release.ps1 -SkipBuild
```

## Credits, Attribution & License

- **Upstream Origin**: SelaBar is a modified and extended fork of [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) (*DeskNotch by Bruh Labs*, [`yashsrivasta7a`](https://github.com/yashsrivasta7a)).
- **Official Fork Permission**: Developed with explicit upstream permission granted in [**Issue #9 — Permission to fork and modify DeskNotch**](https://github.com/yashsrivasta7a/deskNotch/issues/9).
- **License**: Released under the [**MIT License**](LICENSE), retaining the original copyright notice (`Copyright (c) 2026 Devezio`).

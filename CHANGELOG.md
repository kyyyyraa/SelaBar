# Changelog

All notable changes to **SelaBar** are documented in this file.

## [0.4.1] - 2026-12-25

### Added
- **Interactive Tutorial & What's New Modal**:
  - Automatically appears on fresh install (`lastSeenVersion` empty) and after every new version update (`lastSeenVersion != CURRENT_VERSION`), with full skip support (`Lewati`, `×`, `Esc`, `Mulai Pakai`) and keyboard navigation (`←`/`→`).
  - Features 7 animated preview slides inside a gradient stage + dark footer covering **Dive Mode**, **Realtime Live Voice & Hybrid**, **Teleprompter + Mode Suara**, **Musik Full-Bleed HD & Badge Sumber**, **Focus Satelit Liquid Metaball**, **Cuaca Volumetrik & Kalender**, and **OpenBot, Google Calendar & Cari**.
  - Includes a direct **`Atur di Pengaturan →`** button on every slide that closes the modal, persists `lastSeenVersion`, and jumps straight to the matching Settings tab.
  - Can be reopened anytime from **Settings → General → App Updates → `Tutorial`**.

## [0.4.0] - 2026-12-25

### Added
- **Teleprompter Tab + Floating Control Pill + Voice-Follow Mode**:
  - Dedicated `Teleprompter` tab right below your laptop webcam in both Notch and Dynamic Island modes (toggleable under **Settings → Layout**).
  - Features an eye-line reading guide, top/bottom fade masks, mouse-wheel scrubbing, `Space`/click play-pause, `R` reset, `Up`/`Down` speed adjustment, and a built-in multiline script editor (auto-saved).
  - **Floating bottom control pill** with Start/Pause, Rewind, Speed (`−` / `1.0x` / `+`), **Voice Mode (`Suara` / `Voice`)**, Font Size (`A-` / `A+`), and Edit button; stays open automatically while playing or editing.
  - **Voice-Activated Auto-Scroll**: 175–3800 Hz vocal bandpass filter, lock-free atomic peak-hold, dual-threshold hysteresis tuned for quiet built-in laptop mics, and `680ms` natural inter-word hang-time. Automatically releases the microphone when paused, closed, or switching tabs.
- **Dive Mode (`Settings → Assistant → Dive`)**:
  - Direct cursor-first desktop automation inspired by DeskDive/Freefall: fast clicks without long text popups, compact borderless status bubble next to the real OS cursor (legacy ghost cursor removed), and continuous hands-free voice loop.
- **Adaptive Vision-First Control, Guide Overlay & Optional Dexter-1 0.8B**:
  - Lightweight screen ring-buffer diffing (`screen_ring.rs`), UIA-Edit-first typing with visual verification, `hover` action, and native `maximize` / `minimize` / `restore` window actions.
  - Automatic on-screen **Guide Overlay** annotations when asking for explanations.
  - Built-in DXGI GPU readiness detection plus optional local **Dexter-1 0.8B** downloader and auto-start under Settings.
- **Realtime Duplex Live Voice & Hybrid Execution (`Settings → Voice`)**:
  - Choose between **Local (Whisper + TTS)** and **Realtime Duplex (Gemini Live API / OpenAI Realtime)** with **Barge-in** speech interruption.
  - Optional **Hybrid mode**: real-time voice via Gemini Live while routing desktop execution tasks to your configured Router/Model.
  - Added 15s WebSocket keepalive pings, 3× auto-reconnect on transient network drops (`os error 10060`), post-reconnect context sync, and clean stop cancellation.
- **HD Expanded Cover Art & Media Source Badges**:
  - Clicking album art in the **Music** tab now expands it **full-bleed** across the left side of the notch (`540–820px × 220px`), dissolving seamlessly rightward into synced lyrics via Direct2D linear alpha masking (`push_linear_alpha_mask_layer`).
  - Upgraded artwork decoding to `1024px` **Lanczos3** with crispness sharpening for small thumbnails, plus asynchronous **`800×800`** studio album cover lookup via iTunes Search API.
  - Added automatic player source detection (**Spotify**, **YouTube Music**, **YouTube**, **Apple Music**, **SoundCloud**, **Browser**) and crisp circular badges on both **Home** (enlarged `~112×112` cover art) and **Music** tabs.
- **Settings Search Bar & Liquid Animations**:
  - Instant deep search across all Settings sections (including `dive_mode`, `live_voice_engine`, `realtime_provider`, `soul.md`, etc.) with framed highlight and auto-scroll.
  - Added smooth **liquid animations** across the **Chat AI session selector**, toggle switches (elastic thumb stretch), Settings sidebar indicator (speed-reactive vertical stretch), and section/card transitions.
- **Volumetric Weather Icons & Liquid Glass Engine**:
  - Upgraded all 8 weather icons (`Sun`, `Moon`, `Cloud`, `CloudSun`, `CloudRain`, `CloudLightning`, `CloudFog`, `CloudSnow`) to layered gradient SVGs inspired by Apple Weather.
  - Added a lightweight **Liquid Glass** backdrop engine and animated **Phone Share** arrival notification pill.

### Changed & Improved
- **Smart Detached Focus Timer (Metaball Liquid Separation)**:
  - Keeps the Focus ring + countdown **inside** the Notch/Island when no music is playing.
  - When music plays alongside Focus, the Focus ring detaches smoothly to the **LEFT** with a concave gooey Direct2D metaball bridge after the shell closes; hover stretches snugly to reveal exact `MM:SS`.
- **Browser Auto-Shrink**: Added detection for **Phi** and **Zen** alongside Chromium browsers (**Chrome, Edge, Brave, Ardia**).
- **Cursor Bubble & Calendar Polish**: Removed neon borders and drop shadows from Pause/Dive cursor bubbles with proper text auto-wrap; restored clean **Calendar** date-grid styling for today, selected date, and holiday cells.
- **Version Metadata**: Replaced hardcoded `0.3.3` User-Agent strings with `env!("CARGO_PKG_VERSION")`.

### Fixed
- Eliminated Gemini Live `os error 10060` disconnects, non-clipping Voice popup wrapping, and stale stop/barge-in handling.
- Fixed Gmail search loops, WhatsApp/ZapFast send-vs-mic mistakes, Antigravity model-tier switch loops, and Wayground quiz review loops.
- Fixed Focus liquid separation timing so the metaball animation runs visibly after the notch finishes collapsing.
- Fixed double-tooltip overlap on expanded Music cover art titles and tuned expanded Music width/height to stay compact.

### Verified
- **In-App Update Notification**: Startup (15s delay) + 6-hourly background GitHub Releases check (API + redirect fallback), notification hub entry (`selabar://update`), `UpdateAvailable` notch popup, and 1-click installer download in **Settings → General**.
- `cargo test`: **265 passed, 0 failed**.

---

## [0.3.3] - 2026-12-14
- Apple Weather multi-city cards & direct notch hourly forecast.
- Multi-display support & Follow Cursor mode.
- Frameless Shelf, Phone Share (LAN QR transfer), and removed legacy `Call` tab.
- Adaptive compact solo Companion widths and short localized Indonesian dates.
- Collapsible `SOUL` / `MEMORY` cards, color-coded editable multiline memories, Routing Priority ordering, 2-Finger Tab Swipe toggle, and compact Local Neural TTS scan UI.
- Complete synchronized screenshot delete & rename across disk, Shelf Files, pins, and Clipboard History.

## [0.3.2] - 2026-12-10
- Google Calendar OAuth 2.0 2-way sync (with Generate & Copy Login Link), frameless calendar grid, and Event Detail View.
- OpenBot Desktop 2-way integration & DPAPI-secured local MCP Bridge.
- Dedicated Assistant tab (`SOUL.md`, `Memory`, AI API Keys), separated per-agent Hooks (Claude Code, Codex CLI, OpenCode, Antigravity, ZCode), and non-AI Translate toggle in Mode Ask.

## [0.3.1] - 2026-12-04
- Full English / Bahasa Indonesia UI localization switch, Shelf drag-out, native AI CLI usage monitor, and stability fixes.

## [0.3.0] - 2026-11-30
- Borderless pure-black Dynamic Island mode, Hover Tab Dock, 2-Finger Swipe, New Mode Ask (Instant Calculator & Spotlight launcher), Silent Fullscreen Screen AI (`Ctrl+Alt+Z`), Smart Meeting Join, Sound Output switcher, and in-app update notification popup.

## [0.2.0] - 2026-11-26
- Pure Rust + Direct2D + Win32 rewrite with Live Voice AI (Whisper STT + Edge Neural TTS), synced LRCLIB lyrics, approval cards, and Windows installer.

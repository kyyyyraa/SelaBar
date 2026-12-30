<p align="center">
  <img src="assets/logo.png" alt="SelaBar Logo" width="96" />
</p>

<h1 align="center">SelaBar v0.4.2</h1>

<p align="center">
  <strong>Dynamic Island, Dynamic Notch &amp; Desktop AI Companion untuk Windows (Pure Rust + Direct2D)</strong>
</p>

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest">
    <img src="https://img.shields.io/github/v/release/kyyyyraa/SelaBar?style=flat-square&color=0284c7&label=Release" alt="Rilis Terbaru" />
  </a>
  <img src="https://img.shields.io/badge/Platform-Windows%2010%2F11-0ea5e9?style=flat-square" alt="Platform Windows 10/11" />
  <img src="https://img.shields.io/badge/Dibangun%20dengan-Rust%20%2B%20Direct2D-ea580c?style=flat-square" alt="Dibangun dengan Rust + Direct2D" />
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/kyyyyraa/SelaBar?style=flat-square&color=10b981" alt="Lisensi MIT" />
  </a>
  <a href="https://sociabuzz.com/kyyyyraa">
    <img src="https://img.shields.io/badge/Dukung%20Karya-SociaBuzz-f97316?style=flat-square&logo=buymeacoffee&logoColor=white" alt="Dukung di SociaBuzz" />
  </a>
</p>

<p align="center">
  🇺🇸 <a href="README.md"><strong>English</strong></a> &nbsp;|&nbsp; 🇮🇩 <strong>Bahasa Indonesia</strong>
</p>

<p align="center">
  <img src="assets/preview/hero-desktop.png" alt="SelaBar v0.4.1 UI Asli — Dynamic Island & AI Companion di Windows" width="860" />
</p>

---

## Video Peluncuran SelaBar v0.4.1

https://github.com/user-attachments/assets/49cb3445-0cde-4007-9b5c-757abb1a69f5

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest"><strong>⬇ Unduh SelaBar v0.4.2</strong></a> &nbsp;•&nbsp;
  <a href="CHANGELOG.md"><strong>📋 Changelog</strong></a> &nbsp;•&nbsp;
  <a href="https://github.com/kyyyyraa/SelaBar/stargazers"><strong>⭐ Kasih Star di GitHub</strong></a>
</p>

<p align="center">
  <em>Kalau SelaBar berguna buat workflow kamu, jangan lupa klik ⭐ <strong>Star</strong> di GitHub supaya makin banyak yang menemukan proyek ini!</em>
</p>

---

**SelaBar** adalah aplikasi Dynamic Island & Dynamic Notch native Windows yang ringan (~14 MB), responsif, dan bebas WebView. Proyek ini merupakan *fork* dan pengembangan lanjutan dari [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) oleh **Bruh Labs** (`yashsrivasta7a`). Dibangun dengan Rust, Direct2D, dan Win32 API untuk menghadirkan asisten AI suara/teks/layar, kontrol musik dengan lirik *real-time*, notifikasi pintar, rak file cepat, kalender Indonesia, serta pengingat rapat 1-klik langsung di tepi layar.

## Cuplikan Fitur (UI Asli v0.4.1)

| Home Glance & Kuota AI | Closed Dynamic Island + Focus Terpisah |
| :---: | :---: |
| <img src="assets/preview/home-glance.png" alt="UI asli SelaBar v0.4.1 Home Glance dengan cuaca, badge musik dan kuota AGY" width="420" /> | <img src="assets/preview/closed-lyrics.png" alt="UI asli SelaBar v0.4.1 Closed Dynamic Island dengan orb Focus terpisah" width="420" /> |
| **Musik Ringkas & Sampul Full-Bleed HD** | **Mode Ask: Kalkulator Instan & Translate 2 Kolom** |
| <img src="assets/preview/music-lyrics.png" alt="UI asli SelaBar v0.4.1 Musik Ringkas dan Full-Bleed HD Lirik" width="420" /> | <img src="assets/preview/ask-ai.png" alt="UI asli SelaBar v0.4.1 Mode Ask Kalkulator dan Translate 2 Kolom" width="420" /> |
| **Teleprompter + Pil Mode Suara** | **Phone Share QR LAN** |
| <img src="assets/preview/teleprompter.png" alt="UI asli SelaBar v0.4.1 Teleprompter dengan pil kontrol bawah" width="420" /> | <img src="assets/preview/phone-share.png" alt="UI asli SelaBar v0.4.1 Phone Share QR LAN" width="420" /> |

<p align="center">
  <strong>Live Voice AI (<code>Ctrl+Alt+V</code>) &amp; Dive Mode</strong><br />
  <img src="assets/preview/voice-ai.png" alt="UI asli SelaBar v0.4.1 Live Voice Listening Bar" width="520" />
</p>

## Fitur Utama

### 1. Dynamic Island Mode (Borderless `#000000`) & Classic Notch
- **Dua Gaya Tampilan**: Pilih **Dynamic Island** (pil melayang hitam pekat `#000000` tanpa border dengan dimensi proporsional) atau **Classic Notch** di **Settings**, dengan animasi spring mulus via Direct2D + Win32.
- **Hover Tab Dock & Gestur Geser 2 Jari**: Saat di mode Island, ikon tab disembunyikan bersih — arahkan kursor ke tepi bawah untuk mengekspansi *tab dock* ke bawah atau gunakan geser 2 jari untuk berpindah tab, lengkap dengan penempatan privacy LED yang rapi.
- **Auto-Shrink Pintar (Chromium, Ardia, Phi & Zen)**: Deteksi jendela aktif serta *auto-shrink* otomatis di browser Chromium (Chrome, Edge, Brave, **Ardia**) serta **Phi** dan **Zen**, plus *auto-tuck* saat layar penuh.
- **7 Tab Terintegrasi**:
  - **Home (Glance)**: Ringkasan jam (`24 Jam / 12 Jam`), tanggal, **ikon cuaca awan volumetrik ala Apple Weather**, kartu media dengan cover art lebih besar (`~112×112`) + **badge logo sumber**, status meeting, maskot Cloud 3D, dan daftar tugas cepat.
  - **Focus & Tasks (Satelit Liquid Pintar)**: Saat tidak ada musik, ring fokus tetap berada rapi di dalam Notch/Island. Begitu musik aktif bersamaan, ring fokus **memisah secara liquid ke kiri** dengan animasi leher **metaball Direct2D** — idle menampilkan sisa menit, hover melebar pas menampilkan `MM:SS`.
  - **Clipboard & Files (Shelf)**: Rak drag-and-drop file sementara, **Phone Share** via QR LAN (lengkap dengan animasi pil file masuk), dan riwayat clipboard teks & gambar cepat.
  - **Music & Lyrics + Sound Output Switcher**: Kontrol media Windows (SMTC), **badge sumber pemutar** (Spotify, YouTube Music, YouTube, Apple Music, SoundCloud, Browser), klik cover art untuk **memperbesar full-bleed HD** (`1024px` Lanczos3 + auto-fetch cover studio `800×800`) yang menyatu gradasi alpha mulus ke lirik **LRCLIB**, **Ambient Album Art Glow**, serta panel **Sound Output & Volume**.
  - **Calendar & Sinkronisasi Google Calendar 2-Arah (OAuth 2.0)**: Tampilan kalender bulanan *frameless* dengan kontras tanggal yang jelas, titik warna tiap kalender, **Hari Libur Nasional & Cuti Bersama Indonesia (2025–2027)** offline, dan **Detail Event** saat diklik (avatar peserta, lokasi, **Google Maps**, *Open in Google Calendar*, serta tombol **Join Meeting** 1-klik). Terhubung via Desktop PKCE OAuth (lengkap dengan tombol **Generate & Salin Link**) dengan auto-sync 5 menit dan tambah/edit/hapus jadwal 2-arah.
  - **Chat AI (`Alt+C`) — Multi-Sesi & Pemulihan Konteks (`↻ Lanjut`)**: Selector sesi & channel OpenBot dengan animasi **liquid morph**, tambah/ganti sesi (`+ Baru`, `/new`), tombol **Stop**, serta pemulihan konteks otomatis (**↻ Lanjut** / `"lanjutin"`).
  - **Teleprompter (BARU di v0.4.0)**: Tab teleprompter tepat di bawah webcam dengan fade atas-bawah, garis panduan mata, scrub scroll wheel, editor naskah multiline (tersimpan otomatis), serta **pil kontrol melayang di bawah notch** (Mulai/Jeda, Ulang, Kecepatan `−`/`+`, Ukuran Teks `A-`/`A+`, Edit, dan **Mode Suara**). Aktifkan **Mode Suara** agar teks bergulir halus *hanya saat kamu berbicara* (bandpass vokal 175–3800 Hz + atomic peak-hold + jeda `680ms`) dan otomatis melepas mikrofon saat dijeda/ditutup.
- **Modal Panduan & Yang Baru Interaktif (Diperbarui di v0.4.2)**: Otomatis muncul saat pemasangan baru dan setelah pembaruan versi (menampilkan ringkasan **Yang baru di v0.4.2** khusus saat update) dengan 7 slide animasi alur cara pakai (buka notch & pindah tab, ngobrol suara dengan tutup otomatis saat pamit, tugas layar & kartu izin, atur tab browser lewat suara, musik & lirik, Fokus & Teleprompter, serta Integrasi & Cari pengaturan), tombol lewati kapan saja (`Lewati` / `Esc`), dan pintasan langsung ke bagian Pengaturan terkait. Bisa dibuka ulang kapan saja di **Pengaturan → Umum → Pembaruan Aplikasi → `Panduan`**.
- **Notifications (+ Klik Kanan DND)**: Pusat riwayat notifikasi Windows dengan tombol salin **OTP** 1-klik, balas cepat, notifikasi update aplikasi, dan mode *Do Not Disturb*.

### 2. New Mode Ask (`Ctrl+Alt+C`): Kalkulator Instan, Translate & Spotlight Launcher
- **Desain Minimalis Baru**: Menampilkan maskot **Cloud** dengan input multi-baris rapi, Aurora bottom rim, dan ikon **Translate (`文A`)** instan sebelum mengetik.
- **Kalkulator Instan (`=`) & Translate Non-AI**: Ketik ekspresi matematika diakhiri `=` (`21 x 70 =` → `1.470`) atau terjemahkan teks langsung dari notch dengan tombol **↵ Salin** — cepat dan tanpa memakan kuota AI.
- **Spotlight App Launcher**: Ketik nama aplikasi (misal `chrome`) dan SelaBar langsung menawarkan tombol **↵ Buka** secepat Spotlight macOS tanpa membebani AI.

### 3. Smart Meeting Join (Google Meet, Microsoft Teams & Zoom)
- Popup alarm & jadwal rapat di Dynamic Island dilengkapi tombol **Join** 1-klik:
  - **Google Meet**: Langsung membuka tab baru di browser aktif.
  - **Microsoft Teams & Zoom**: Otomatis mengecek aplikasi desktop terlebih dahulu dan *fallback* mulus ke versi web apabila aplikasi desktop tidak terpasang.

### 4. Mode AI Baru: Dive Mode, Kontrol Adaptif Vision + Guide & Realtime Duplex Live Voice
- **Dive Mode (`Settings → Asisten → Dive`)**: Mode eksekusi langsung ala DeskDive/Freefall — klik cepat langsung memakai kursor asli (ghost cursor lama dihapus), gelembung status ringkas tanpa border/shadow neon di dekat kursor, tanpa popup teks panjang, dan siap lanjut rekaman terus-menerus.
- **Mode Adaptif Vision-First & Guide Overlay**: Kontrol desktop cerdas dengan ring-buffer layar ringan, pengetikan UIA-Edit-first + verifikasi visual, aksi `hover`, serta `maximize`/`minimize`/`restore` native. Otomatis menggambar coretan **Guide Overlay** di layar saat kamu meminta penjelasan.
- **Dukungan Opsional Dexter-1 0.8B Lokal**: Deteksi kesiapan GPU via DXGI otomatis lengkap dengan downloader model & auto-start opsional untuk GPU NVIDIA CUDA (fallback otomatis ke UIA + Vision Cloud untuk GPU lain).
- **Realtime Duplex Live Voice & Mode Hybrid (`Settings → Voice`)**: Pilih mesin suara **Lokal (Whisper + TTS)** atau **Realtime Duplex (Gemini Live API / OpenAI Realtime)** dengan **Barge-in**, keepalive ping 15 detik + auto-reconnect, dan opsi **Hybrid** (suara via Gemini Live, eksekusi layar via Router/Model pilihanmu).
- **Silent Fullscreen Screen AI (`Ctrl+Alt+Z`)**: Tangkap layar penuh secara instan tanpa kedip dan langsung kirim ke Chat AI untuk dianalisis tanpa perlu menempel gambar manual.
- **Shortcut Suara & AI**: `Ctrl+Alt+V` (**Live Voice AI**), `Ctrl+Alt+D` (**Dikte langsung ke kursor**), `Ctrl+Alt+C` (**Mode Ask** cepat), serta `Esc` (dengan penghentian suara yang bersih saat berpindah ke Mode Ask).
- **Downloader Model Whisper Bawaan & Edge Neural TTS**: Pilihan unduhan model **CPU (~190 MB)** atau **CUDA (~882 MB)** ke `%APPDATA%\SelaBar\`, serta suara neural alami (*Gadis / Ardi*) dengan fallback otomatis ke suara offline Windows (*Andika*).

### 5. Companion Interaktif, Multi-Display, Integrasi & Pembaruan v0.4.0
- **Highlight v0.4.0** (daftar lengkap di [CHANGELOG.md](CHANGELOG.md)):
  - **Tab Teleprompter** tepat di bawah webcam dengan pil kontrol mengambang di bawah notch dan **Mode Suara** (gulir otomatis saat bicara, berhenti saat diam).
  - **Dive Mode, Kontrol Adaptif Vision + Guide Overlay, Dexter-1 0.8B** opsional, dan **Realtime Duplex Live Voice / Mode Hybrid**.
  - **Satelit Focus Liquid** (menyatu saat tanpa musik, memisah **ke kiri** dengan animasi metaball saat musik aktif), **animasi liquid** di Chat AI, toggle switch, sidebar & transisi Settings, serta **Search Bar** di jendela Pengaturan.
  - **Cover Art Music Full-Bleed HD** (`1024px` Lanczos3 + auto-fetch `800×800` + gradasi alpha-mask Direct2D menyatu ke lirik), **badge logo sumber pemutar**, art Home lebih besar, dan **ikon cuaca awan volumetrik ala Apple Weather**.
  - **Liquid Glass Engine**, gelembung kursor Pause/Dive tanpa border neon, kontras grid Kalender kembali tajam, animasi pil Phone Share masuk, serta deteksi auto-shrink browser **Phi / Zen**.
- **Highlight v0.3.3**: Cuaca Multi-Kota ala Apple Weather + ramalan per jam langsung di notch, Multi-Display & Ikuti Kursor, Shelf frameless + Phone Share QR LAN, kartu `SOUL` / `MEMORY` collapsible, dan hapus/rename screenshot tuntas.
- **Integrasi OpenBot Desktop (2-Arah & MCP)**: Sambungkan SelaBar ke **OpenBot** dengan deteksi otomatis daftar bot & channel (lengkap dengan avatar khas OpenBot), kirim chat AI langsung ke bot pilihanmu, plus **Local MCP Bridge** terenkripsi DPAPI agar OpenBot bisa membaca & mengelola jadwal kalender, tugas, rak file, serta notifikasi SelaBar.
- **Koneksi Google Calendar (Gmail OAuth 2.0 · 2-Arah)**: Di **Settings → Integrasi**, UI tampil ringkas berupa kartu logo **OpenBot** dan **Google Calendar (Gmail)** — klik logonya untuk membuka pengaturannya. Tersedia tombol **Generate & Salin Link**, sinkronisasi otomatis, serta **Asisten Setup Ramah Pemula**.
- **Notch Hooks AI Agent & Pilihan Jawaban Interaktif**: Aktifkan hook satu per satu untuk **Claude Code, Codex CLI, OpenCode, Antigravity (`agy`), dan ZCode**, plus tab **Asisten** terpisah untuk `SOUL.md`, **Memory**, dan API Key AI.
- **Installer Resmi & Auto-Update Bertanda Tangan**: Tersedia `SelaBar-v0.4.2-Setup.exe` (terdaftar resmi di *Windows Settings → Apps*, Start Menu & Desktop shortcut) lengkap dengan cek update otomatis saat startup + tiap 6 jam serta verifikasi tanda tangan installer di **Pengaturan → Umum**.

### 6. Multi-Provider AI (Auto-Fallback), Approval Card & Keamanan
- Mendukung **Google Gemini (AI Studio API Key)**, **OpenAI-Compatible**, serta **Local / Custom Router** dengan auto-fallback bila salah satu endpoint limit/error, serta mode akses **Auto / Manual**.
- API Key, token OAuth Google, dan MCP secret dienkripsi per-pengguna menggunakan **Windows DPAPI**, disertai perlindungan anti-SSRF pada `web_fetch`, validasi perintah read-only, dan named pipe khusus koneksi lokal untuk Approval Card **Claude Code / Codex / OpenCode / Antigravity / ZCode**.

---

## Cara Download & Menjalankan (GitHub Releases)

1. **Rekomendasi (Installer)**: Unduh **`SelaBar-v0.4.2-Setup.exe`** dari halaman [GitHub Releases](https://github.com/kyyyyraa/SelaBar/releases/latest) dan jalankan — otomatis memasang ke `%LOCALAPPDATA%\Programs\SelaBar`, membuat shortcut Start Menu & Desktop, serta terdaftar resmi di *Windows Settings → Apps* untuk uninstall bersih.
2. **Opsi Portabel**: Unduh **`SelaBar-v0.4.2-win64-portable.zip`** atau **`SelaBar.exe`** langsung.
3. *(Opsional)* Buka **Settings → Integrasi** dan klik logo **OpenBot** atau **Google Calendar** untuk menyambungkan integrasi 2-arah (atau minta bantuan asisten SelaBar langsung di Chat/Ask!).
4. *(Opsional)* Untuk mengaktifkan input suara offline (Whisper), tekan `Ctrl+Alt+V` lalu pilih **Download** → pilih versi **CPU (~190 MB)** atau **CUDA (~882 MB)**.
5. Buka **Settings → Asisten** untuk mengisi Google Gemini (AI Studio API Key), endpoint OpenAI-Compatible, atau Local Router, `SOUL.md`, Memori, serta Mode Akses (**Auto / Manual**).

## Hotkey Default

| Shortcut | Fungsi |
| :--- | :--- |
| `Ctrl+Alt+V` | Live Voice AI |
| `Ctrl+Alt+D` | Dikte suara langsung ke aplikasi aktif |
| `Ctrl+Alt+C` | New Mode Ask (Kalkulator, Spotlight App Launcher & Tanya AI) |
| `Ctrl+Alt+Z` | Screenshot layar penuh senyap (tanpa kedip) langsung ke Chat AI |
| `Alt+C` | Buka tab Chat AI |
| `Esc` | Hentikan AI / Voice atau tutup popup aktif |

*(Semua shortcut bisa diubah langsung di **Settings → Voice → Global Hotkeys**).*

## Build dari Source (Windows)

Prasyarat: Rust toolchain stabil + Windows 10/11 SDK (`rc.exe`).

```powershell
# Jalankan unit test
cargo test -- --skip resolves_whisper_cuda_and_model_locally

# Build binary release (otomatis menyematkan icon.ico & metadata v0.4.2)
cargo build --release --bin SelaBar

# Kemas aset rilis ke folder dist\
powershell -ExecutionPolicy Bypass -File .\scripts\package-release.ps1 -SkipBuild
```

## Kredit, Asal Proyek & Lisensi

- **Proyek Asal**: SelaBar merupakan *fork* yang dimodifikasi dan dikembangkan dari [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) (*DeskNotch by Bruh Labs*, [`yashsrivasta7a`](https://github.com/yashsrivasta7a)).
- **Izin Resmi & Kontribusi**: Dikembangkan setelah mendapatkan izin resmi pada [**Issue #9 — Permission to fork and modify DeskNotch**](https://github.com/yashsrivasta7a/deskNotch/issues/9).
- **Lisensi**: Dirilis di bawah [**MIT License**](LICENSE), dengan tetap mempertahankan pemberitahuan hak cipta asli (`Copyright (c) 2026 Devezio`).

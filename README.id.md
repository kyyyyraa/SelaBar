<p align="center">
  <img src="assets/logo.png" alt="SelaBar Logo" width="96" />
</p>

<h1 align="center">SelaBar v0.3.3</h1>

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
  <img src="assets/preview/hero-desktop.png" alt="SelaBar v0.3.0 Dynamic Island & AI Companion di Desktop Windows" width="860" />
</p>

---

## Video Peluncuran SelaBar v0.3.0

https://github.com/user-attachments/assets/525fea7c-55de-41cc-aa0b-54871dbd77cb

<p align="center">
  <a href="https://github.com/kyyyyraa/SelaBar/releases/latest"><strong>⬇ Unduh SelaBar v0.3.3</strong></a> &nbsp;•&nbsp;
  <a href="https://github.com/kyyyyraa/SelaBar/stargazers"><strong>⭐ Kasih Star di GitHub</strong></a>
</p>

<p align="center">
  <em>Kalau SelaBar berguna buat workflow kamu, jangan lupa klik ⭐ <strong>Star</strong> di GitHub supaya makin banyak yang menemukan proyek ini!</em>
</p>

---

**SelaBar** adalah aplikasi Dynamic Island & Dynamic Notch native Windows yang ringan (~14 MB), responsif, dan bebas WebView. Proyek ini merupakan *fork* dan pengembangan lanjutan dari [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) oleh **Bruh Labs** (`yashsrivasta7a`). Dibangun dengan Rust, Direct2D, dan Win32 API untuk menghadirkan asisten AI suara/teks/layar, kontrol musik dengan lirik *real-time*, notifikasi pintar, rak file cepat, kalender Indonesia, serta pengingat rapat 1-klik langsung di tepi layar.

## Cuplikan Fitur Unggulan (UI Baru v0.3.0)

| Home Glance & Hover Tab Dock | Closed Dynamic Island + Lirik Real-Time |
| :---: | :---: |
| <img src="assets/preview/home-glance.png" alt="Dynamic Island Home Glance dengan Hover Tab Dock" width="420" /> | <img src="assets/preview/closed-lyrics.png" alt="Closed Dynamic Island Idle & Lirik Real-Time" width="420" /> |
| **Music & Synced Lyrics** | **New Mode Ask: Kalkulator, Spotlight & AI** |
| <img src="assets/preview/music-lyrics.png" alt="Music Player & Lirik Tersinkronisasi Real-Time" width="420" /> | <img src="assets/preview/ask-ai.png" alt="Mode Ask Minimalis Baru dengan Kalkulator, Spotlight & AI" width="420" /> |
| **Calendar Indonesia & Smart Meeting Join** | **Clipboard, Files Shelf & Focus Timer** |
| <img src="assets/preview/calendar.png" alt="Kalender Indonesia & Smart Meeting Join Google Meet, Teams, Zoom" width="420" /> | <img src="assets/preview/extras-shelf-focus.png" alt="Clipboard, Files Shelf & Pomodoro Focus Desk" width="420" /> |

<p align="center">
  <strong>Live Voice AI (<code>Ctrl+Alt+V</code>) &amp; Silent Screen AI (<code>Ctrl+Alt+Z</code>)</strong><br />
  <img src="assets/preview/voice-ai.png" alt="Live Voice AI Whisper & Silent Fullscreen Screen AI" width="520" />
</p>

## Fitur Utama

### 1. Dynamic Island Mode (Borderless `#000000`) & Classic Notch
- **Dua Gaya Tampilan**: Pilih **Dynamic Island** (pil melayang hitam pekat `#000000` tanpa border dengan dimensi proporsional) atau **Classic Notch** di **Settings**, dengan animasi spring mulus via Direct2D + Win32.
- **Hover Tab Dock & Gestur Geser 2 Jari**: Saat di mode Island, ikon tab disembunyikan bersih — arahkan kursor ke tepi bawah untuk mengekspansi *tab dock* ke bawah atau gunakan geser 2 jari untuk berpindah tab, lengkap dengan penempatan privacy LED yang rapi.
- **Auto-Shrink Pintar (Termasuk Browser Chromium & Ardia)**: Deteksi jendela aktif serta *auto-shrink* di browser berbasis Chromium (Chrome, Edge, Brave, **Ardia**) dan *auto-tuck* saat layar penuh.
- **6 Tab Terintegrasi**:
  - **Home (Glance)**: Ringkasan jam (`24 Jam / 12 Jam`), tanggal, status media/meeting, maskot Cloud 3D, dan daftar tugas cepat.
  - **Clipboard & Files (Shelf)**: Rak drag-and-drop file sementara sekaligus riwayat clipboard teks & gambar cepat.
  - **Music & Lyrics + Sound Output Switcher**: Kontrol media Windows (SMTC), lirik tersinkronisasi *real-time* (LRCLIB) dengan lebar Island dinamis mengikuti panjang lirik, **Ambient Album Art Glow**, serta panel **Sound Output & Volume** (klik ikon headphone).
  - **Calendar & Sinkronisasi Google Calendar 2-Arah (OAuth 2.0)**: Tampilan kalender bulanan *frameless* dengan titik warna tiap kalender, **Hari Libur Nasional & Cuti Bersama Indonesia (2025–2027)** offline, dan **Detail Event** saat diklik (avatar peserta, lokasi, **Google Maps**, *Open in Google Calendar*, serta tombol **Join Meeting** 1-klik). Terhubung langsung via Desktop PKCE OAuth (lengkap dengan tombol **Generate & Salin Link** untuk multi-browser), auto-sync 5 menit, serta tambah/edit/hapus jadwal 2-arah.
  - **Notifications (+ Klik Kanan DND)**: Pusat riwayat notifikasi Windows dengan tombol salin **OTP** 1-klik, balas cepat, dan mode *Do Not Disturb*.
  - **Chat AI (`Alt+C`) — Multi-Sesi & Pemulihan Konteks (`↻ Lanjut`)**: Tambah dan berpindah sesi obrolan baru (`+ Baru`, `/new`) tanpa mengganggu obrolan sebelumnya, tombol **Stop**, serta pemulihan konteks otomatis (**↻ Lanjut** / `"lanjutin"`) bila eksekusi terhenti atau terkena limit.

### 2. New Mode Ask (`Ctrl+Alt+C`): Kalkulator Instan, Translate & Spotlight Launcher
- **Desain Minimalis Baru**: Menampilkan maskot **Cloud** dengan input multi-baris rapi, Aurora bottom rim, dan ikon **Translate (`文A`)** instan sebelum mengetik.
- **Kalkulator Instan (`=`) & Translate Non-AI**: Ketik ekspresi matematika diakhiri `=` (`21 x 70 =` → `1.470`) atau terjemahkan teks langsung dari notch dengan tombol **↵ Salin** — cepat dan tanpa memakan kuota AI.
- **Spotlight App Launcher**: Ketik nama aplikasi (misal `chrome`) dan SelaBar langsung menawarkan tombol **↵ Buka** secepat Spotlight macOS tanpa membebani AI.

### 3. Smart Meeting Join (Google Meet, Microsoft Teams & Zoom)
- Popup alarm & jadwal rapat di Dynamic Island dilengkapi tombol **Join** 1-klik:
  - **Google Meet**: Langsung membuka tab baru di browser aktif.
  - **Microsoft Teams & Zoom**: Otomatis mengecek aplikasi desktop terlebih dahulu dan *fallback* mulus ke versi web apabila aplikasi desktop tidak terpasang.

### 4. Silent Fullscreen Screen AI (`Ctrl+Alt+Z`), Live Voice AI & Whisper
- **Silent Fullscreen Screen AI (`Ctrl+Alt+Z`)**: Tangkap layar penuh secara instan tanpa kedip dan langsung kirim ke Chat AI untuk dianalisis tanpa perlu menempel gambar manual.
- **Shortcut Suara & AI**: `Ctrl+Alt+V` (**Live Voice AI**), `Ctrl+Alt+D` (**Dikte langsung ke kursor**), `Ctrl+Alt+C` (**Mode Ask** cepat), serta `Esc` (dengan penghentian suara yang bersih saat berpindah ke Mode Ask).
- **Downloader Model Whisper Bawaan & Edge Neural TTS**: Pilihan unduhan model **CPU (~190 MB)** atau **CUDA (~882 MB)** ke `%APPDATA%\SelaBar\`, serta suara neural alami (*Gadis / Ardi*) dengan fallback otomatis ke suara offline Windows (*Andika*).

### 5. Companion Interaktif, Multi-Display, Integrasi & Pembaruan v0.3.3
- **Pembaruan & Fitur Baru v0.3.3**:
  - **Cuaca Multi-Kota ala Apple Weather & Ramalan Per Jam Langsung**: Klaster cuaca minimalis langsung di samping jam — klik langsung di notch untuk membuka **ramalan per jam**, atau kelola *My Location* dan kota tersimpan (lengkap dengan pencarian Open-Meteo) di **Settings → Companion → Cuaca**.
  - **Ukuran Notch Adaptif & Tanggal Singkat Indonesia**: Notch solo Focus/Calendar lebih ringkas tanpa ruang kosong dan tanggal ringkas berbahasa Indonesia konsisten (`Min, 13 Des 2026`).
  - **Shelf Frameless, Phone Share & Hapus Screenshot Tuntas**: Desain ulang `Clipboard | Files` tanpa kotak berlebih dengan tombol **Phone** (transfer file via QR LAN) di pojok kanan atas, animasi transisi mulus (tab `Call` dihapus bersih), pembersihan otomatis item file hilang, serta hapus/rename notifikasi screenshot yang bersih tuntas di disk, **Shelf Files**, pin, dan **Clipboard**.
  - **Dukungan Multi-Display & Ikuti Kursor**: Pilih layar secara spesifik atau aktifkan mode *Ikuti Kursor* di **Settings → Umum → System**.
  - **Pengaturan Asisten & Suara Lebih Rapi**: Kartu `SOUL` & `MEMORY` tertutup di awal hingga diklik, entri Memori berwarna dan bisa diedit inline dengan dot kategori statis, urutan Routing di atas provider API Key, toggle **Swipe 2 Jari Ganti Tab**, dan **Scan TTS** minimalis.
- **Integrasi OpenBot Desktop (2-Arah & MCP)**: Sambungkan SelaBar ke **OpenBot** dengan deteksi otomatis daftar bot & channel (lengkap dengan avatar khas OpenBot), kirim chat AI langsung ke bot pilihanmu, plus **Local MCP Bridge** terenkripsi DPAPI agar OpenBot bisa membaca & mengelola jadwal kalender, tugas, rak file, serta notifikasi SelaBar.
- **Koneksi Google Calendar (Gmail OAuth 2.0 · 2-Arah)**: Di **Settings → Integrasi**, UI kini tampil ringkas berupa kartu logo **OpenBot** dan **Google Calendar (Gmail)** — klik logonya untuk membuka pengaturannya. Tersedia tombol **Generate & Salin Link** (praktis ditempel ke browser mana saja), sinkronisasi otomatis, serta **Asisten Setup Ramah Pemula**.
- **Notch Hooks AI Agent & Pilihan Jawaban Interaktif**: Aktifkan hook satu per satu untuk **Claude Code, Codex CLI, OpenCode, Antigravity (`agy`), dan ZCode** (izin eksekusi & pilihan opsi A/B/C langsung di notch), plus tab **Asisten** terpisah untuk `SOUL.md`, **Memory**, dan API Key AI.
- **Installer Resmi & Auto-Update**: Tersedia `SelaBar-v0.3.3-Setup.exe` (terdaftar resmi di *Windows Settings → Apps*, Start Menu & Desktop shortcut) plus pemeriksaan update otomatis ke GitHub Releases.

### 6. Multi-Provider AI (Auto-Fallback), Approval Card & Keamanan
- Mendukung **Google Gemini (AI Studio API Key)**, **OpenAI-Compatible**, serta **Local / Custom Router** dengan auto-fallback bila salah satu endpoint limit/error, serta mode akses **Auto / Manual**.
- API Key, token OAuth Google, dan MCP secret dienkripsi per-pengguna menggunakan **Windows DPAPI**, disertai perlindungan anti-SSRF pada `web_fetch`, validasi perintah read-only, dan named pipe khusus koneksi lokal untuk Approval Card **Claude Code / Codex / OpenCode / Antigravity / ZCode**.

---

## Cara Download & Menjalankan (GitHub Releases)

1. **Rekomendasi (Installer)**: Unduh **`SelaBar-v0.3.3-Setup.exe`** dari halaman [GitHub Releases](https://github.com/kyyyyraa/SelaBar/releases/latest) dan jalankan — otomatis memasang ke `%LOCALAPPDATA%\Programs\SelaBar`, membuat shortcut Start Menu & Desktop, serta terdaftar resmi di *Windows Settings → Apps* untuk uninstall bersih.
2. **Opsi Portabel**: Unduh **`SelaBar-v0.3.3-win64-portable.zip`** atau **`SelaBar.exe`** langsung.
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

# Build binary release (otomatis menyematkan icon.ico & metadata v0.3.3)
cargo build --release --bin SelaBar

# Kemas aset rilis ke folder dist\
powershell -ExecutionPolicy Bypass -File .\scripts\package-release.ps1 -SkipBuild
```

## Kredit, Asal Proyek & Lisensi

- **Proyek Asal**: SelaBar merupakan *fork* yang dimodifikasi dan dikembangkan dari [**DeskNotch**](https://github.com/yashsrivasta7a/deskNotch) (*DeskNotch by Bruh Labs*, [`yashsrivasta7a`](https://github.com/yashsrivasta7a)).
- **Izin Resmi & Kontribusi**: Dikembangkan setelah mendapatkan izin resmi pada [**Issue #9 — Permission to fork and modify DeskNotch**](https://github.com/yashsrivasta7a/deskNotch/issues/9).
- **Lisensi**: Dirilis di bawah [**MIT License**](LICENSE), dengan tetap mempertahankan pemberitahuan hak cipta asli (`Copyright (c) 2026 Devezio`).

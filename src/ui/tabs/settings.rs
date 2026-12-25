use crate::backend::agent_hooks::{
    inspect_agent_hooks_status, install_agent_hook, uninstall_agent_hook, AgentHookStatus,
    AgentHookTarget,
};
use crate::backend::ai_usage;
use crate::backend::bridge_server::BridgeServerController;
use crate::backend::clipboard;
use crate::backend::dexter::DexterManager;
use crate::backend::display;
use crate::backend::gcal;
use crate::backend::integrations;
use crate::backend::store::StoreManager;
use crate::backend::system;
use crate::backend::updater::{self, UpdateReleaseInfo};
use crate::backend::web::clean_city_name;
use crate::events::{
    AiLimitItem, DexterStatusSnapshot, DisplayInfo, HwndHandle, OpenBotAgentInfo,
    OpenBotChannelInfo, UiEvent, UiSender, WeatherGeoCandidate, WeatherSnapshot,
};
use crate::logic::memory;
use crate::logic::router::{self, AiProviderKind};
use crate::state::{avatar_hex, tr, AiMemoryEntry, Settings};
use crate::ui::d2d::{Color, D2dEngine, Rect, TextStyle};
use crate::ui::icons::IconId;
use crate::ui::tabs::conversation::{draw_openbot_avatar, draw_openbot_channel_avatar};
use crate::ui::tabs::home::weather_card_gradient;
use crate::ui::widgets::{
    draw_icon_btn, draw_pill_btn, draw_segmented, draw_switch_visual, CursorKind, HitRegistry,
    ScrollState, TextInputState, TextInputStyle, UiInput, VK_ESCAPE,
};
use crate::voice::{
    downloader::{self, WhisperBackendKind},
    hotkey::{self, HotkeyBindings},
    whisper, VoiceManager,
};
use chrono::Local;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Notch,
    Companion,
    Assistant,
    Voice,
    Integrations,
    Layout,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AssistantCard {
    #[default]
    Soul,
    Memory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationPanel {
    OpenBot,
    GoogleCalendar,
}

#[derive(Debug, Clone, Copy)]
pub struct SettingsSearchItem {
    pub key: &'static str,
    pub section: SettingsSection,
    pub path_id: &'static str,
    pub path_en: &'static str,
    pub title_id: &'static str,
    pub title_en: &'static str,
    pub desc_id: &'static str,
    pub desc_en: &'static str,
    pub keywords: &'static [&'static str],
    pub approx_y_ratio: f32,
    pub open_assistant_card: Option<AssistantCard>,
    pub open_integration: Option<IntegrationPanel>,
}

pub const SETTINGS_SEARCH_INDEX: &[SettingsSearchItem] = &[
    // Notch (9)
    SettingsSearchItem {
        key: "shell_mode",
        section: SettingsSection::Notch,
        path_id: "Notch · Bentuk Bar",
        path_en: "Notch · Bar Shape",
        title_id: "Notch / Dynamic Island",
        title_en: "Notch / Dynamic Island",
        desc_id: "Pilih menempel di tepi atas layar atau kapsul melayang dengan tab bawah",
        desc_en: "Choose flush top edge notch or floating capsule with bottom tabs",
        keywords: &["notch", "dynamic island", "island", "kapsul", "bentuk", "shape", "bar", "shell"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "notch_size",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan",
        path_en: "Notch · Appearance",
        title_id: "Ukuran Notch",
        title_en: "Notch Size",
        desc_id: "Atur skala notch: Kecil, Normal, atau Besar",
        desc_en: "Adjust notch scale: Small, Normal, or Large",
        keywords: &["ukuran", "size", "scale", "skala", "kecil", "besar", "notch"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "time_format",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan",
        path_en: "Notch · Appearance",
        title_id: "Format Jam",
        title_en: "Clock Format",
        desc_id: "Pilih format 24 jam (21:30) atau 12 jam (9:30 PM)",
        desc_en: "Choose 24-hour (21:30) or 12-hour (9:30 PM) format",
        keywords: &["jam", "clock", "time", "format", "24h", "12h", "am", "pm"],
        approx_y_ratio: 0.28,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ui_language",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan",
        path_en: "Notch · Appearance",
        title_id: "Bahasa Antarmuka",
        title_en: "Interface Language",
        desc_id: "Ganti bahasa aplikasi antara English dan Indonesia",
        desc_en: "Switch app language between English and Indonesian",
        keywords: &["bahasa", "language", "indonesia", "english", "id", "en", "ui"],
        approx_y_ratio: 0.34,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "two_finger_swipe",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan",
        path_en: "Notch · Appearance",
        title_id: "Swipe 2 Jari Ganti Tab",
        title_en: "2-Finger Tab Swipe",
        desc_id: "Geser dua jari di trackpad untuk berpindah tab notch",
        desc_en: "Slide two fingers horizontally on trackpad to switch notch tabs",
        keywords: &["swipe", "gesture", "trackpad", "2 jari", "two finger", "tab"],
        approx_y_ratio: 0.40,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "home_cards",
        section: SettingsSection::Notch,
        path_id: "Notch · Kartu Home",
        path_en: "Notch · Home Cards",
        title_id: "Kartu Home",
        title_en: "Home Cards",
        desc_id: "Pilih maks. 4 kartu aktif: Companion, Now playing, Tasks, Status, AI usage",
        desc_en: "Pick up to 4 active cards: Companion, Now playing, Tasks, Status, AI usage",
        keywords: &["kartu", "cards", "home", "music", "tasks", "status", "companion"],
        approx_y_ratio: 0.50,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_usage",
        section: SettingsSection::Notch,
        path_id: "Notch · AI Usage",
        path_en: "Notch · AI Usage",
        title_id: "AI Usage & Kuota CLI",
        title_en: "AI Usage & CLI Quota",
        desc_id: "Pantau kuota Gemini/AGY, OpenAI Codex, dan Claude Code otomatis",
        desc_en: "Monitor Gemini/AGY, OpenAI Codex, and Claude Code quotas automatically",
        keywords: &["ai usage", "usage", "kuota", "quota", "agy", "antigravity", "codex", "claude", "limit"],
        approx_y_ratio: 0.72,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "lyrics_on_closed",
        section: SettingsSection::Notch,
        path_id: "Notch · Notch Tertutup",
        path_en: "Notch · Closed Notch",
        title_id: "Lirik di Notch Tertutup",
        title_en: "Lyrics on Closed Notch",
        desc_id: "Tampilkan baris lirik menggantikan jam saat musik diputar",
        desc_en: "Replace the clock with the active lyric line while music plays",
        keywords: &["lirik", "lyrics", "closed", "tertutup", "musik", "music"],
        approx_y_ratio: 0.88,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "catch_screenshots",
        section: SettingsSection::Notch,
        path_id: "Notch · Notch Tertutup",
        path_en: "Notch · Closed Notch",
        title_id: "Tangkap Screenshot ke Notch",
        title_en: "Open on Screenshot",
        desc_id: "Tangkap screenshot baru langsung ke Shelf notch",
        desc_en: "Catch new screenshots directly into the notch Shelf",
        keywords: &["screenshot", "tangkapan layar", "capture", "shelf", "ss", "snip"],
        approx_y_ratio: 0.94,
        open_assistant_card: None,
        open_integration: None,
    },
    // Companion (4)
    SettingsSearchItem {
        key: "avatar",
        section: SettingsSection::Companion,
        path_id: "Companion · Avatar",
        path_en: "Companion · Avatar",
        title_id: "Avatar Companion",
        title_en: "Companion Avatar",
        desc_id: "Pilih karakter animasi atau foto kustom untuk companion",
        desc_en: "Choose animated character or custom photo for the companion",
        keywords: &["avatar", "companion", "ghost", "karakter", "pet", "foto", "photo", "maskot"],
        approx_y_ratio: 0.05,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "companion_mode",
        section: SettingsSection::Companion,
        path_id: "Companion · Perilaku",
        path_en: "Companion · Behavior",
        title_id: "Mode Companion",
        title_en: "Companion Mode",
        desc_id: "Atur tampilan mode companion: Waktu, Musik, atau Tidur",
        desc_en: "Set companion mode behavior: Time, Music, or Sleep",
        keywords: &["companion mode", "mode", "behavior", "perilaku", "aktif"],
        approx_y_ratio: 0.45,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "companion_sleeps",
        section: SettingsSection::Companion,
        path_id: "Companion · Perilaku",
        path_en: "Companion · Behavior",
        title_id: "Tidur Otomatis Companion",
        title_en: "Companion Auto-Sleep",
        desc_id: "Kapan companion tertidur otomatis (malam, idle, otomatis, atau tidak pernah)",
        desc_en: "When the companion falls asleep (night, idle, auto, or never)",
        keywords: &["sleep", "tidur", "idle", "night", "malam", "companion"],
        approx_y_ratio: 0.65,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "focus_minutes",
        section: SettingsSection::Companion,
        path_id: "Companion · Fokus",
        path_en: "Companion · Focus",
        title_id: "Durasi Fokus (Pomodoro)",
        title_en: "Focus Duration (Pomodoro)",
        desc_id: "Atur durasi sesi fokus bawaan dalam menit",
        desc_en: "Set default focus timer session duration in minutes",
        keywords: &["focus", "fokus", "pomodoro", "timer", "menit", "minutes"],
        approx_y_ratio: 0.85,
        open_assistant_card: None,
        open_integration: None,
    },
    // Assistant (14)
    SettingsSearchItem {
        key: "soul_md",
        section: SettingsSection::Assistant,
        path_id: "Asisten · SOUL.md",
        path_en: "Assistant · SOUL.md",
        title_id: "SOUL.md (Kepribadian AI)",
        title_en: "SOUL.md (AI Persona)",
        desc_id: "Sunting instruksi karakter, gaya bahasa, dan aturan asisten",
        desc_en: "Edit persona instructions, tone, and rules for the assistant",
        keywords: &["soul", "soul.md", "persona", "kepribadian", "prompt", "system prompt", "karakter"],
        approx_y_ratio: 0.02,
        open_assistant_card: Some(AssistantCard::Soul),
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_memory",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Memory",
        path_en: "Assistant · Memory",
        title_id: "Memory Jangka Panjang",
        title_en: "Long-Term Memory",
        desc_id: "Kelola fakta, preferensi, dan konteks yang diingat asisten",
        desc_en: "Manage facts, preferences, and context remembered by the assistant",
        keywords: &["memory", "memori", "ingatan", "fakta", "facts", "preferensi"],
        approx_y_ratio: 0.05,
        open_assistant_card: Some(AssistantCard::Memory),
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_workspace_dir",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Workspace",
        path_en: "Assistant · Workspace",
        title_id: "Folder Kerja AI",
        title_en: "AI Workspace Directory",
        desc_id: "Direktori kerja default untuk operasi file dan perintah asisten",
        desc_en: "Default working directory for assistant file and command tasks",
        keywords: &["workspace", "folder", "direktori", "directory", "cwd", "path"],
        approx_y_ratio: 0.25,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_api_key",
        section: SettingsSection::Assistant,
        path_id: "Asisten · API Key",
        path_en: "Assistant · API Key",
        title_id: "API Key & Provider AI",
        title_en: "API Keys & AI Providers",
        desc_id: "Atur API Key dan model untuk Gemini, OpenAI, atau 9Router lokal",
        desc_en: "Configure API keys and models for Gemini, OpenAI, or local 9Router",
        keywords: &["api key", "apikey", "key", "provider", "llm", "model", "token"],
        approx_y_ratio: 0.42,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_gemini",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Gemini",
        path_en: "Assistant · Gemini",
        title_id: "Google Gemini",
        title_en: "Google Gemini",
        desc_id: "Konfigurasi API Key Google AI Studio dan model Gemini",
        desc_en: "Configure Google AI Studio API key and Gemini model",
        keywords: &["gemini", "google", "ai studio", "aizasy", "flash", "pro"],
        approx_y_ratio: 0.44,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_openai",
        section: SettingsSection::Assistant,
        path_id: "Asisten · OpenAI",
        path_en: "Assistant · OpenAI",
        title_id: "OpenAI / Groq / OpenRouter",
        title_en: "OpenAI / Groq / OpenRouter",
        desc_id: "Endpoint kompatibel OpenAI, API key, dan pilihan model",
        desc_en: "OpenAI-compatible endpoint, API key, and model selection",
        keywords: &["openai", "gpt", "gpt-4o", "groq", "openrouter", "sk-"],
        approx_y_ratio: 0.44,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_router",
        section: SettingsSection::Assistant,
        path_id: "Asisten · 9Router",
        path_en: "Assistant · 9Router",
        title_id: "9Router / Router Lokal",
        title_en: "9Router / Local Router",
        desc_id: "Hubungkan Ollama, LM Studio, atau server 9Router lokal",
        desc_en: "Connect Ollama, LM Studio, or local 9Router server",
        keywords: &["9router", "router", "ollama", "lm studio", "local", "lokal", "localhost"],
        approx_y_ratio: 0.44,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_access_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Izin Aksi",
        path_en: "Assistant · Permissions",
        title_id: "Izin Aksi AI (Auto / Manual)",
        title_en: "AI Action Permission (Auto / Manual)",
        desc_id: "Tentukan apakah aksi sensitif dijalankan otomatis atau minta konfirmasi",
        desc_en: "Choose whether sensitive actions run automatically or prompt for approval",
        keywords: &["izin", "access", "permission", "auto", "manual", "approval", "konfirmasi"],
        approx_y_ratio: 0.54,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dive_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Mode Dive (DeskDive / Freefall)",
        title_en: "Dive Mode (DeskDive / Freefall)",
        desc_id: "Eksekusi klik langsung tanpa popup output panjang; status ringkas tampil di kursor asli",
        desc_en: "Direct click execution without long output popups; compact status right at the real cursor",
        keywords: &["dive", "dive mode", "mode dive", "deskdive", "skydive", "freefall", "cursor", "kursor"],
        approx_y_ratio: 0.67,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_control_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Mode Kontrol AI (Guide / Background / Drive)",
        title_en: "AI Control Mode (Guide / Background / Drive)",
        desc_id: "Pilih Guide (panah saja), Background (tanpa rebut mouse), Drive, atau Dry-run",
        desc_en: "Choose Guide (arrows only), Background (no mouse hijack), Drive, or Dry-run",
        keywords: &["mode kontrol", "control mode", "guide", "guide mode", "background", "background mode", "drive", "drive mode", "dry-run", "dry run", "overlay"],
        approx_y_ratio: 0.68,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_screen_stream",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Stream Layar Otomatis",
        title_en: "Automatic Screen Stream",
        desc_id: "Aktifkan ring-buffer frame layar ringan saat Live Voice atau tugas desktop",
        desc_en: "Enable lightweight screen ring-buffer during Live Voice or desktop tasks",
        keywords: &["screen capture", "stream layar", "screen stream", "layar", "ring buffer", "capture"],
        approx_y_ratio: 0.72,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_private_window",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Mode Privat (Masking Window Lain)",
        title_en: "Private Mode (Mask Other Windows)",
        desc_id: "Sembunyikan area di luar jendela aktif saat mengirim tangkapan layar ke AI",
        desc_en: "Mask areas outside the active window when sending screen captures to AI",
        keywords: &["private window", "mode privat", "masking", "privasi", "privacy", "sensor"],
        approx_y_ratio: 0.75,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_streaming_actions",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Streaming Aksi Per-Baris",
        title_en: "Line-by-Line Action Streaming",
        desc_id: "Jalankan aksi pertama segera sementara perintah berikutnya masih streaming",
        desc_en: "Execute the first action immediately while subsequent commands stream in",
        keywords: &["streaming aksi", "streaming actions", "dsl", "line", "sse", "cepat"],
        approx_y_ratio: 0.78,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_fast_decider",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Mesin AI Desktop",
        path_en: "Assistant · Desktop AI Engine",
        title_id: "Fast Decider Model (Opsional)",
        title_en: "Fast Decider Model (Optional)",
        desc_id: "Model ringan khusus untuk memilih elemen UI lebih cepat",
        desc_en: "Lightweight model override for fast UI element disambiguation",
        keywords: &["fast decider", "decider", "flash-lite", "tier 2", "model ringan"],
        approx_y_ratio: 0.81,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Dexter-1 0.8B (Pointer Visual)",
        title_en: "Dexter-1 0.8B (Visual Pointer)",
        desc_id: "Model lokal penunjuk koordinat layar akurat dengan fallback Vision Cloud",
        desc_en: "Local screen coordinate pointer model with automatic Vision Cloud fallback",
        keywords: &["dexter", "dexter-1", "0.8b", "pointer", "grounding", "visual", "download"],
        approx_y_ratio: 0.90,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter_gpu",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Kesiapan GPU untuk Dexter",
        title_en: "GPU Readiness for Dexter",
        desc_id: "Deteksi GPU, VRAM, dan dukungan CUDA untuk menjalankan Dexter secara lokal",
        desc_en: "Detect GPU, VRAM, and CUDA support for running Dexter locally",
        keywords: &["gpu", "vram", "cuda", "nvidia", "rtx", "hardware", "dexter"],
        approx_y_ratio: 0.91,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter_remote",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Server Dexter Remote (RunPod / LAN)",
        title_en: "Remote Dexter Server (RunPod / LAN)",
        desc_id: "Hubungkan Dexter-1 ke server GPU lain lewat WebSocket ws://.../ws",
        desc_en: "Connect Dexter-1 to another GPU machine via WebSocket ws://.../ws",
        keywords: &["runpod", "lan", "remote", "websocket", "ws", "dexter server", "url"],
        approx_y_ratio: 0.96,
        open_assistant_card: None,
        open_integration: None,
    },
    // Voice (11)
    SettingsSearchItem {
        key: "live_voice_engine",
        section: SettingsSection::Voice,
        path_id: "Suara · Live Voice",
        path_en: "Voice · Live Voice",
        title_id: "Live Voice Engine",
        title_en: "Live Voice Engine",
        desc_id: "Pilih mesin percakapan suara: Lokal (Whisper + TTS) atau Realtime Duplex",
        desc_en: "Choose voice engine: Local (Whisper + TTS) or Realtime Duplex",
        keywords: &["live voice", "realtime", "duplex", "realtime duplex", "engine", "voice engine", "live api"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_barge_in",
        section: SettingsSection::Voice,
        path_id: "Suara · Realtime Duplex",
        path_en: "Voice · Realtime Duplex",
        title_id: "Barge-in (Potong Suara)",
        title_en: "Barge-in (Interrupt Speech)",
        desc_id: "Otomatis memotong suara asisten saat kamu mulai berbicara",
        desc_en: "Automatically interrupt assistant speech when you start talking",
        keywords: &["barge-in", "barge", "potong", "interrupt", "sela", "vad"],
        approx_y_ratio: 0.05,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_provider",
        section: SettingsSection::Voice,
        path_id: "Suara · Realtime Duplex",
        path_en: "Voice · Realtime Duplex",
        title_id: "Gemini Live / OpenAI Realtime",
        title_en: "Gemini Live / OpenAI Realtime",
        desc_id: "Pilih provider Realtime Duplex berlatensi rendah",
        desc_en: "Choose low-latency Realtime Duplex provider",
        keywords: &["gemini live", "openai realtime", "realtime", "duplex", "provider", "native audio"],
        approx_y_ratio: 0.08,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_model",
        section: SettingsSection::Voice,
        path_id: "Suara · Realtime Duplex",
        path_en: "Voice · Realtime Duplex",
        title_id: "Model Realtime Live",
        title_en: "Realtime Live Model",
        desc_id: "Model audio native untuk Gemini Live atau OpenAI Realtime",
        desc_en: "Native audio model for Gemini Live or OpenAI Realtime",
        keywords: &["realtime model", "aoede", "gpt-4o-realtime", "native audio", "gemini live"],
        approx_y_ratio: 0.14,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_use_router_executor",
        section: SettingsSection::Voice,
        path_id: "Suara · Realtime Duplex",
        path_en: "Voice · Realtime Duplex",
        title_id: "Executor Router SelaBar (Hybrid)",
        title_en: "SelaBar Router Executor (Hybrid)",
        desc_id: "Gemini Live jadi STT+TTS saja; aksi & logika dijalankan Router/Agen SelaBar",
        desc_en: "Use Gemini Live as STT+TTS only; desktop actions run via SelaBar Router/Agent",
        keywords: &["hybrid", "router", "executor", "gemini live", "stt", "tts", "kuota", "quota"],
        approx_y_ratio: 0.18,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_send_screen",
        section: SettingsSection::Voice,
        path_id: "Suara · Realtime Duplex",
        path_en: "Voice · Realtime Duplex",
        title_id: "Kirim Frame Layar (~1 fps)",
        title_en: "Send Screen Frames (~1 fps)",
        desc_id: "Kirim konteks layar otomatis ke sesi Realtime Duplex",
        desc_en: "Automatically stream screen context into Realtime Duplex sessions",
        keywords: &["frame layar", "1 fps", "send screen", "realtime screen", "gemini live"],
        approx_y_ratio: 0.20,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "tts_enabled",
        section: SettingsSection::Voice,
        path_id: "Suara · TTS",
        path_en: "Voice · TTS",
        title_id: "Balasan Suara (TTS)",
        title_en: "Voice Replies (TTS)",
        desc_id: "Bacakan jawaban asisten menggunakan suara neural atau offline",
        desc_en: "Read assistant replies aloud using neural or offline voices",
        keywords: &["tts", "balasan suara", "text to speech", "speaker", "gadis", "edge"],
        approx_y_ratio: 0.30,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "primary_voice",
        section: SettingsSection::Voice,
        path_id: "Suara · TTS",
        path_en: "Voice · TTS",
        title_id: "Suara Utama & TTS Lokal",
        title_en: "Primary Voice & Local TTS",
        desc_id: "Pilih suara TTS utama dan folder model TTS lokal",
        desc_en: "Pick primary TTS voice and custom local TTS model folder",
        keywords: &["suara utama", "voice", "piper", "local tts", "folder tts", "neural"],
        approx_y_ratio: 0.36,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "noise_suppression",
        section: SettingsSection::Voice,
        path_id: "Suara · Mikrofon",
        path_en: "Voice · Microphone",
        title_id: "Redam Bising (Noise Suppression)",
        title_en: "Noise Suppression",
        desc_id: "Atur penyaringan suara latar mikrofon: Off, Auto, atau Strong",
        desc_en: "Tune microphone background noise filtering: Off, Auto, or Strong",
        keywords: &["noise suppression", "noise", "bising", "mic", "mikrofon", "redam", "filter"],
        approx_y_ratio: 0.44,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "mic_test",
        section: SettingsSection::Voice,
        path_id: "Suara · Mikrofon",
        path_en: "Voice · Microphone",
        title_id: "Tes Mikrofon",
        title_en: "Microphone Test",
        desc_id: "Uji tangkapan suara mikrofon dan transkripsi STT lokal",
        desc_en: "Test microphone capture and local STT transcription",
        keywords: &["tes mic", "mic test", "mikrofon", "microphone", "rekam"],
        approx_y_ratio: 0.48,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "whisper",
        section: SettingsSection::Voice,
        path_id: "Suara · Whisper STT",
        path_en: "Voice · Whisper STT",
        title_id: "Whisper STT (CPU / CUDA)",
        title_en: "Whisper STT (CPU / CUDA)",
        desc_id: "Unduh runtime dan model Whisper lokal untuk pengenalan suara offline",
        desc_en: "Download local Whisper runtime and model for offline speech recognition",
        keywords: &["whisper", "stt", "speech to text", "transkripsi", "cpu", "cuda", "download"],
        approx_y_ratio: 0.62,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "hotkeys",
        section: SettingsSection::Voice,
        path_id: "Suara · Shortcut",
        path_en: "Voice · Hotkeys",
        title_id: "Global Hotkey (Voice / Ask / Chat)",
        title_en: "Global Hotkeys (Voice / Ask / Chat)",
        desc_id: "Ubah pintasan keyboard untuk Voice, Dikte, Ask, Chat, dan Screen AI",
        desc_en: "Customize global keyboard shortcuts for Voice, Dictate, Ask, Chat, and Screen AI",
        keywords: &["hotkey", "shortcut", "pintasan", "keyboard", "ctrl+alt", "dikte", "ask", "screen ai"],
        approx_y_ratio: 0.85,
        open_assistant_card: None,
        open_integration: None,
    },
    // Integrations (4)
    SettingsSearchItem {
        key: "openbot",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · OpenBot",
        path_en: "Integrations · OpenBot",
        title_id: "OpenBot",
        title_en: "OpenBot",
        desc_id: "Hubungkan workspace agen OpenBot, token, dan routing obrolan",
        desc_en: "Connect OpenBot agent workspace, token, and chat routing",
        keywords: &["openbot", "bot", "agent", "mcp", "workspace", "channel"],
        approx_y_ratio: 0.05,
        open_assistant_card: None,
        open_integration: Some(IntegrationPanel::OpenBot),
    },
    SettingsSearchItem {
        key: "google_calendar",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Google Calendar",
        path_en: "Integrations · Google Calendar",
        title_id: "Google Calendar",
        title_en: "Google Calendar",
        desc_id: "Sinkronisasi jadwal Google Calendar dengan OAuth Client ID",
        desc_en: "Sync Google Calendar events via OAuth Client ID",
        keywords: &["google calendar", "calendar", "kalender", "gcal", "jadwal", "oauth"],
        approx_y_ratio: 0.15,
        open_assistant_card: None,
        open_integration: Some(IntegrationPanel::GoogleCalendar),
    },
    SettingsSearchItem {
        key: "agent_hooks",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Agent Hooks",
        path_en: "Integrations · Agent Hooks",
        title_id: "Agent Hooks (Claude / OpenCode / ZCode)",
        title_en: "Agent Hooks (Claude / OpenCode / ZCode)",
        desc_id: "Pasang hook notifikasi & approval dari coding agent lokal",
        desc_en: "Install notification and approval hooks from local coding agents",
        keywords: &["agent hooks", "hooks", "hook", "claude code", "opencode", "zcode", "approval"],
        approx_y_ratio: 0.55,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "bridge_server",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Bridge Server",
        path_en: "Integrations · Bridge Server",
        title_id: "Bridge Server (MCP / HTTP)",
        title_en: "Bridge Server (MCP / HTTP)",
        desc_id: "Aktifkan server bridge lokal beserta port dan secret key",
        desc_en: "Enable local bridge server with configurable port and secret key",
        keywords: &["bridge server", "bridge", "port", "secret", "mcp", "server", "19480"],
        approx_y_ratio: 0.80,
        open_assistant_card: None,
        open_integration: None,
    },
    // Layout (1)
    SettingsSearchItem {
        key: "display",
        section: SettingsSection::Layout,
        path_id: "Tata Letak · Monitor",
        path_en: "Layout · Display",
        title_id: "Pilih Monitor / Display",
        title_en: "Display / Monitor Selection",
        desc_id: "Tentukan layar tempat notch tampil (Primary atau monitor sekunder)",
        desc_en: "Choose which monitor hosts the notch (Primary or secondary display)",
        keywords: &["display", "monitor", "layar", "screen", "tata letak", "layout", "primary"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    // General (5)
    SettingsSearchItem {
        key: "start_on_boot",
        section: SettingsSection::General,
        path_id: "Umum · Startup",
        path_en: "General · Startup",
        title_id: "Jalankan Saat Windows Dimulai",
        title_en: "Start on Boot",
        desc_id: "Buka SelaBar secara otomatis ketika login ke Windows",
        desc_en: "Launch SelaBar automatically when signing in to Windows",
        keywords: &["auto start", "autostart", "startup", "boot", "windows", "mulai otomatis"],
        approx_y_ratio: 0.05,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "hide_visibility",
        section: SettingsSection::General,
        path_id: "Umum · Visibilitas",
        path_en: "General · Visibility",
        title_id: "Fullscreen, Browser & Hide in Screenshots",
        title_en: "Fullscreen, Browser & Hide in Screenshots",
        desc_id: "Atur sembunyi otomatis saat fullscreen, browser, atau screenshot",
        desc_en: "Configure auto-hide on fullscreen, browsers, or screenshots",
        keywords: &["fullscreen", "tuck", "browser", "hide in screenshots", "dnd", "do not disturb"],
        approx_y_ratio: 0.28,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "weather",
        section: SettingsSection::General,
        path_id: "Umum · Cuaca",
        path_en: "General · Weather",
        title_id: "Cuaca & Lokasi Kota",
        title_en: "Weather & City Location",
        desc_id: "Aktifkan cuaca di notch dan kelola daftar kota favorit",
        desc_en: "Enable weather on the notch and manage saved cities",
        keywords: &["cuaca", "weather", "kota", "city", "lokasi", "location", "suhu"],
        approx_y_ratio: 0.52,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "update",
        section: SettingsSection::General,
        path_id: "Umum · Pembaruan",
        path_en: "General · Updates",
        title_id: "Pembaruan Aplikasi (Update)",
        title_en: "Software Updates",
        desc_id: "Periksa versi terbaru SelaBar di GitHub dan pasang pembaruan",
        desc_en: "Check GitHub for the latest SelaBar release and install updates",
        keywords: &["update", "pembaruan", "versi", "version", "github", "upgrade", "rilis"],
        approx_y_ratio: 0.85,
        open_assistant_card: None,
        open_integration: None,
    },
];

pub fn search_settings_index(query: &str) -> Vec<&'static SettingsSearchItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(i32, usize, &'static SettingsSearchItem)> = Vec::new();

    for (idx, item) in SETTINGS_SEARCH_INDEX.iter().enumerate() {
        let title_id_l = item.title_id.to_lowercase();
        let title_en_l = item.title_en.to_lowercase();
        let path_id_l = item.path_id.to_lowercase();
        let path_en_l = item.path_en.to_lowercase();
        let desc_id_l = item.desc_id.to_lowercase();
        let desc_en_l = item.desc_en.to_lowercase();
        let key_l = item.key.to_lowercase();

        let mut all_match = true;
        let mut score = 0i32;
        for tok in &tokens {
            let mut tok_hit = 0i32;
            if title_id_l == *tok || title_en_l == *tok || key_l == *tok {
                tok_hit = tok_hit.max(120);
            } else if title_id_l.contains(tok) || title_en_l.contains(tok) {
                tok_hit = tok_hit.max(85);
            }
            if key_l.contains(tok) || path_id_l.contains(tok) || path_en_l.contains(tok) {
                tok_hit = tok_hit.max(60);
            }
            if item.keywords.iter().any(|kw| {
                let kl = kw.to_lowercase();
                kl == *tok || kl.contains(tok)
            }) {
                tok_hit = tok_hit.max(70);
            }
            if desc_id_l.contains(tok) || desc_en_l.contains(tok) {
                tok_hit = tok_hit.max(30);
            }
            if tok_hit == 0 {
                all_match = false;
                break;
            }
            score += tok_hit;
        }
        if all_match {
            if title_id_l.contains(&q) || title_en_l.contains(&q) {
                score += 60;
            } else if item.keywords.iter().any(|kw| kw.to_lowercase().contains(&q)) {
                score += 40;
            }
            scored.push((score, idx, item));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

pub struct SettingsTabState {
    pub section: SettingsSection,
    pub scroll: ScrollState,
    pub displays: Vec<DisplayInfo>,
    pub assistant_card: Option<AssistantCard>,
    pub mem_items: Vec<AiMemoryEntry>,
    pub mem_loaded: bool,
    pub mem_fact_inp: TextInputState,
    pub mem_cat_idx: usize,
    pub mem_editing_id: Option<String>,
    pub mem_msg: String,
    pub soul_date_str: String,
    pub ai_provider_tab: usize, // 0 = Gemini, 1 = OpenAI, 2 = Local Router
    pub ai_testing: bool,
    pub model_dropdown_open: bool,
    pub model_custom_mode: bool,
    pub gemini_models: Vec<String>,
    pub openai_models: Vec<String>,
    pub router_url_inp: TextInputState,
    pub router_key_inp: TextInputState,
    pub router_model_inp: TextInputState,
    pub gemini_key_inp: TextInputState,
    pub gemini_model_inp: TextInputState,
    pub openai_url_inp: TextInputState,
    pub openai_key_inp: TextInputState,
    pub openai_model_inp: TextInputState,
    pub openbot_url_inp: TextInputState,
    pub openbot_token_inp: TextInputState,
    pub openbot_agent_inp: TextInputState,
    pub openbot_testing: bool,
    pub openbot_online: Option<bool>,
    pub openbot_msg: String,
    pub openbot_agents: Vec<(String, String)>,
    pub ob_workspace_agents: Vec<OpenBotAgentInfo>,
    pub ob_workspace_channels: Vec<OpenBotChannelInfo>,
    pub ob_ws_requested: bool,
    pub ob_mcp_detected: bool,
    pub ob_show_mcp_copy: bool,
    pub ob_show_advanced: bool,
    pub bridge_port_inp: TextInputState,
    pub bridge_secret_inp: TextInputState,
    pub bridge_msg: String,
    pub gcal_client_id_inp: TextInputState,
    pub gcal_client_secret_inp: TextInputState,
    pub gcal_busy: bool,
    pub gcal_msg: String,
    pub gcal_show_guide: bool,
    pub gcal_auth_url: String,
    pub gcal_auth_cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
    pub selected_integration: Option<IntegrationPanel>,
    pub ai_dir_inp: TextInputState,
    pub soul_inp: TextInputState,
    pub soul_msg: String,
    pub hooks_syncing: bool,
    pub hooks_status: String,
    pub hooks_detail: AgentHookStatus,
    pub hooks_msg: String,
    pub local_tts_dir_inp: TextInputState,
    pub local_tts_path_open: bool,
    pub local_tts_msg: String,
    pub router_loaded: bool,
    pub router_models: Vec<String>,
    pub router_msg: String,
    pub mic_test_msg: String,
    pub mic_testing: bool,
    pub whisper_dl_active: bool,
    pub whisper_dl_stage: String,
    pub whisper_dl_pct: f32,
    pub whisper_dl_mb: f32,
    pub whisper_dl_total_mb: f32,
    pub whisper_dl_msg: String,
    pub whisper_cache_valid: bool,
    pub whisper_backend_lbl: Option<String>,
    pub whisper_has_model: bool,
    pub whisper_cpu_ok: bool,
    pub whisper_cuda_ok: bool,
    pub recording_hotkey: Option<usize>,
    pub hotkey_err: String,
    pub voice_dropdown_open: bool,
    pub update_checking: bool,
    pub update_downloading: bool,
    pub update_status: String,
    pub update_info: Option<UpdateReleaseInfo>,
    pub weather_loc_inp: TextInputState,
    pub weather_msg: String,
    pub weather_search_results: Vec<WeatherGeoCandidate>,
    pub weather_search_busy: bool,
    pub weather_search_dirty_ms: Option<u64>,
    pub weather_search_last_q: String,
    pub measured_h: [f32; 7],
    pub nav_indicator_y: f32,
    pub nav_indicator_vel: f32,
    pub section_anim: f32,
    pub last_section: SettingsSection,
    pub asst_panel_anim: f32,
    pub last_assistant_card: Option<AssistantCard>,
    pub integ_panel_anim: f32,
    pub last_integration: Option<IntegrationPanel>,
    pub search_inp: TextInputState,
    pub search_highlight_key: Option<String>,
    pub search_highlight_until_ms: u64,
    pub pending_scroll_y: Option<f32>,
    pub dexter_status: DexterStatusSnapshot,
    pub dexter_status_loaded: bool,
    pub dexter_dl_active: bool,
    pub dexter_dl_stage: String,
    pub dexter_dl_pct: f32,
    pub dexter_dl_mb: f32,
    pub dexter_dl_total_mb: f32,
    pub dexter_dl_msg: String,
    pub dexter_url_inp: TextInputState,
    pub dexter_key_inp: TextInputState,
    pub dexter_show_remote: bool,
    pub dexter_probe_msg: String,
    pub dexter_last_poll_ms: u64,
    pub fast_decider_inp: TextInputState,
    pub realtime_model_inp: TextInputState,
    pub realtime_voice_dropdown_open: bool,
    pub open_tutorial_requested: bool,
}

impl Default for SettingsTabState {
    fn default() -> Self {
        Self {
            section: SettingsSection::Notch,
            scroll: ScrollState::default(),
            displays: Vec::new(),
            assistant_card: None,
            mem_items: Vec::new(),
            mem_loaded: false,
            mem_fact_inp: TextInputState::default(),
            mem_cat_idx: 0,
            mem_editing_id: None,
            mem_msg: String::new(),
            soul_date_str: String::new(),
            ai_provider_tab: 0,
            ai_testing: false,
            model_dropdown_open: false,
            model_custom_mode: false,
            gemini_models: Vec::new(),
            openai_models: Vec::new(),
            router_url_inp: TextInputState::default(),
            router_key_inp: TextInputState::default(),
            router_model_inp: TextInputState::default(),
            gemini_key_inp: TextInputState::default(),
            gemini_model_inp: TextInputState::default(),
            openai_url_inp: TextInputState::default(),
            openai_key_inp: TextInputState::default(),
            openai_model_inp: TextInputState::default(),
            openbot_url_inp: TextInputState::default(),
            openbot_token_inp: TextInputState::default(),
            openbot_agent_inp: TextInputState::default(),
            openbot_testing: false,
            openbot_online: None,
            openbot_msg: String::new(),
            openbot_agents: Vec::new(),
            ob_workspace_agents: Vec::new(),
            ob_workspace_channels: Vec::new(),
            ob_ws_requested: false,
            ob_mcp_detected: false,
            ob_show_mcp_copy: false,
            ob_show_advanced: false,
            bridge_port_inp: TextInputState::default(),
            bridge_secret_inp: TextInputState::default(),
            bridge_msg: String::new(),
            gcal_client_id_inp: TextInputState::default(),
            gcal_client_secret_inp: TextInputState::default(),
            gcal_busy: false,
            gcal_msg: String::new(),
            gcal_show_guide: false,
            gcal_auth_url: String::new(),
            gcal_auth_cancel: None,
            selected_integration: None,
            ai_dir_inp: TextInputState::default(),
            soul_inp: TextInputState::default(),
            soul_msg: String::new(),
            hooks_syncing: false,
            hooks_status: String::new(),
            hooks_detail: AgentHookStatus::default(),
            hooks_msg: String::new(),
            local_tts_dir_inp: TextInputState::default(),
            local_tts_path_open: false,
            local_tts_msg: String::new(),
            router_loaded: false,
            router_models: Vec::new(),
            router_msg: String::new(),
            mic_test_msg: String::new(),
            mic_testing: false,
            whisper_dl_active: false,
            whisper_dl_stage: String::new(),
            whisper_dl_pct: 0.0,
            whisper_dl_mb: 0.0,
            whisper_dl_total_mb: 0.0,
            whisper_dl_msg: String::new(),
            whisper_cache_valid: false,
            whisper_backend_lbl: None,
            whisper_has_model: false,
            whisper_cpu_ok: false,
            whisper_cuda_ok: false,
            recording_hotkey: None,
            hotkey_err: String::new(),
            voice_dropdown_open: false,
            update_checking: false,
            update_downloading: false,
            update_status: String::new(),
            update_info: None,
            weather_loc_inp: TextInputState::default(),
            weather_msg: String::new(),
            weather_search_results: Vec::new(),
            weather_search_busy: false,
            weather_search_dirty_ms: None,
            weather_search_last_q: String::new(),
            measured_h: [460.0, 420.0, 980.0, 820.0, 580.0, 260.0, 460.0],
            nav_indicator_y: 0.0,
            nav_indicator_vel: 0.0,
            section_anim: 1.0,
            last_section: SettingsSection::Notch,
            asst_panel_anim: 1.0,
            last_assistant_card: None,
            integ_panel_anim: 1.0,
            last_integration: None,
            search_inp: TextInputState::default(),
            search_highlight_key: None,
            search_highlight_until_ms: 0,
            pending_scroll_y: None,
            dexter_status: DexterStatusSnapshot::default(),
            dexter_status_loaded: false,
            dexter_dl_active: false,
            dexter_dl_stage: String::new(),
            dexter_dl_pct: 0.0,
            dexter_dl_mb: 0.0,
            dexter_dl_total_mb: 0.0,
            dexter_dl_msg: String::new(),
            dexter_url_inp: TextInputState::default(),
            dexter_key_inp: TextInputState::default(),
            dexter_show_remote: false,
            dexter_probe_msg: String::new(),
            dexter_last_poll_ms: 0,
            fast_decider_inp: TextInputState::default(),
            realtime_model_inp: TextInputState::default(),
            realtime_voice_dropdown_open: false,
            open_tutorial_requested: false,
        }
    }
}

pub fn sec_index(s: SettingsSection) -> usize {
    match s {
        SettingsSection::Notch => 0,
        SettingsSection::Companion => 1,
        SettingsSection::Assistant => 2,
        SettingsSection::Voice => 3,
        SettingsSection::Integrations => 4,
        SettingsSection::Layout => 5,
        SettingsSection::General => 6,
    }
}

fn format_mm_dd_yy_from_meta(path: &std::path::Path) -> String {
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(mtime) = meta.modified() {
            let dt: chrono::DateTime<Local> = mtime.into();
            return dt.format("%m.%d.%y").to_string();
        }
    }
    Local::now().format("%m.%d.%y").to_string()
}

impl SettingsTabState {
    pub fn is_animating(&self) -> bool {
        self.nav_indicator_vel.abs() > 0.5
            || self.section_anim < 0.995
            || self.asst_panel_anim < 0.995
            || self.integ_panel_anim < 0.995
    }

    pub fn refresh_whisper_cache(&mut self) {
        self.whisper_backend_lbl = whisper::active_backend_label();
        self.whisper_has_model = whisper::has_complete_model();
        self.whisper_cpu_ok = whisper::has_cpu_cli() && self.whisper_has_model;
        self.whisper_cuda_ok = whisper::has_cuda_cli() && self.whisper_has_model;
        self.whisper_cache_valid = true;
    }

    pub fn ensure_synced(&mut self, store: &StoreManager, settings: &Settings) {
        if !self.whisper_cache_valid {
            self.refresh_whisper_cache();
        }
        if !self.mem_loaded {
            self.mem_loaded = true;
            self.mem_items = memory::load(store);
        }
        if !self.router_loaded {
            self.router_loaded = true;
            self.displays = display::get_displays_info();
            self.router_url_inp.set_text(&settings.dn_router_base_url);
            let k = store.read_router_api_key(None);
            self.router_key_inp.set_text(&k);
            self.router_model_inp.set_text(&settings.dn_router_model);
            let gk = store.read_gemini_api_key(None);
            self.gemini_key_inp.set_text(&gk);
            let clean_gm = router::normalize_model_id(AiProviderKind::Gemini, &settings.dn_gemini_model);
            self.gemini_model_inp.set_text(if clean_gm.is_empty() {
                router::GEMINI_AUTO_MODEL
            } else {
                &clean_gm
            });
            self.openai_url_inp.set_text(&settings.dn_openai_base_url);
            let ok = store.read_openai_api_key(None);
            self.openai_key_inp.set_text(&ok);
            self.openai_model_inp.set_text(if settings.dn_openai_model.trim().is_empty() {
                router::DEFAULT_OPENAI_MODEL
            } else {
                &settings.dn_openai_model
            });
            self.ai_provider_tab = match settings.dn_ai_primary_provider.trim().to_ascii_lowercase().as_str() {
                "openai" => 1,
                "router" => 2,
                _ => {
                    if !gk.trim().is_empty() || settings.dn_ai_primary_provider.eq_ignore_ascii_case("gemini") {
                        0
                    } else if !ok.trim().is_empty() {
                        1
                    } else {
                        0
                    }
                }
            };
            self.openbot_url_inp.set_text(&settings.openbot_url);
            let obt = store.read_openbot_token(None);
            self.openbot_token_inp.set_text(&obt);
            self.openbot_agent_inp.set_text(&settings.openbot_agent_id);
            self.bridge_port_inp
                .set_text(settings.bridge_server_port.to_string());
            let brs = store.read_bridge_secret(None);
            self.bridge_secret_inp.set_text(&brs);
            self.gcal_client_id_inp.set_text(&settings.gcal_client_id);
            let gsec = store.read_gcal_client_secret(None);
            self.gcal_client_secret_inp.set_text(&gsec);
            self.ai_dir_inp.set_text(&settings.ai_workspace_dir);
            let soul_txt = store.read_soul_md();
            self.soul_inp.multiline = true;
            self.soul_inp.top_align = true;
            self.soul_inp.enter_inserts_newline = true;
            self.soul_inp.set_text(&soul_txt);
            self.mem_fact_inp.multiline = true;
            self.mem_fact_inp.top_align = true;
            self.mem_fact_inp.enter_inserts_newline = false;
            self.soul_date_str = format_mm_dd_yy_from_meta(&store.soul_md_path());
            let st = inspect_agent_hooks_status();
            self.hooks_status = st.summary_line();
            self.hooks_detail = st;
            self.ob_mcp_detected = integrations::read_openbot_mcp_connected(settings.bridge_server_port);
            self.local_tts_dir_inp.set_text(&settings.local_tts_dir);
            self.weather_loc_inp.clear();
            self.dexter_url_inp.set_text(&settings.dexter_server_url);
            let dk = store.read_dexter_api_key(None);
            self.dexter_key_inp.set_text(&dk);
            self.fast_decider_inp.set_text(&settings.ai_fast_decider_model);
            self.realtime_model_inp.set_text(&settings.realtime_model);
        }
    }
}

fn patch_bool(store: &StoreManager, ui: &UiSender, key: &str, val: bool) {
    let mut m = Map::new();
    m.insert(key.to_string(), Value::Bool(val));
    store.patch_settings(Some(ui), m);
}

fn patch_str(store: &StoreManager, ui: &UiSender, key: &str, val: &str) {
    let mut m = Map::new();
    m.insert(key.to_string(), Value::String(val.to_string()));
    store.patch_settings(Some(ui), m);
}

#[allow(clippy::too_many_arguments)]
pub fn draw_settings(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    notch_rect: Rect,
    settings: &Settings,
    custom_photo: &str,
    accent: Color,
    ai_limits: &[AiLimitItem],
    weather: Option<&WeatherSnapshot>,
    weather_cache: &HashMap<String, WeatherSnapshot>,
    hotkey_failures: &[String],
    state: &mut SettingsTabState,
    comp_renderer: &mut crate::ui::companion::CompanionRenderer,
    store: &StoreManager,
    ui: &UiSender,
    voice_mgr: &Arc<VoiceManager>,
    bridge: &Arc<BridgeServerController>,
    dexter: &Arc<DexterManager>,
    rt: &tokio::runtime::Handle,
    input: &UiInput,
) {
    state.ensure_synced(store, settings);

    if state.recording_hotkey.is_none()
        && input.keys.iter().any(|k| k.ctrl && !k.alt && k.vk == 0x46)
    {
        hits.focused_input = Some("input:set_search".to_string());
        state.search_inp.focused = true;
        state.search_inp.sel_anchor = Some(0);
        state.search_inp.cursor = state.search_inp.text.len();
    }
    if state.recording_hotkey.is_none()
        && input.keys.iter().any(|k| k.vk == VK_ESCAPE)
        && (!state.search_inp.text.trim().is_empty()
            || hits.focused_input.as_deref() == Some("input:set_search"))
    {
        state.search_inp.clear();
        if hits.focused_input.as_deref() == Some("input:set_search") {
            hits.focused_input = None;
            state.search_inp.focused = false;
        }
    }

    let standalone = notch_rect.w >= 660.0 || notch_rect.h >= 440.0;
    let area = if standalone {
        Rect::new(
            notch_rect.x + 20.0,
            notch_rect.y + 16.0,
            notch_rect.w - 40.0,
            notch_rect.h - 32.0,
        )
    } else {
        Rect::new(
            notch_rect.x + 14.0,
            notch_rect.y + 40.0,
            notch_rect.w - 28.0,
            notch_rect.h - 52.0,
        )
    };
    let side_w = if standalone { 176.0 } else { 128.0 };
    let side = Rect::new(area.x, area.y, side_w, area.h);
    let body = Rect::new(side.right() + 18.0, area.y, area.w - side_w - 18.0, area.h);

    if standalone {
        d2d.fill_rounded_rect(side, 14.0, Color::white(0.024));
        d2d.stroke_rounded_rect(side, 14.0, 1.0, Color::white(0.06));
    }

    // Subtle vertical separator between sidebar and body
    d2d.draw_line(
        side.right() + 9.0,
        area.y + 6.0,
        side.right() + 9.0,
        area.bottom() - 6.0,
        1.0,
        Color::white(0.055),
    );

    let is_id = settings.is_id();
    let tr_s = |en: &'static str, id: &'static str| crate::state::tr(is_id, en, id);

    let sections = [
        (SettingsSection::Notch, "notch", IconId::Monitor, "Notch"),
        (SettingsSection::Companion, "comp", IconId::Sparkles, "Companion"),
        (SettingsSection::Assistant, "assist", IconId::Cpu, tr_s("Assistant", "Asisten")),
        (SettingsSection::Voice, "voice", IconId::Mic, tr_s("Voice", "Suara")),
        (SettingsSection::Integrations, "integ", IconId::Zap, tr_s("Integrations", "Integrasi")),
        (SettingsSection::Layout, "layout", IconId::Layers, tr_s("Layout", "Tata Letak")),
        (SettingsSection::General, "gen", IconId::Sliders, tr_s("General", "Umum")),
    ];

    let side_pad = if standalone { 10.0 } else { 4.0 };
    let side_inner_x = side.x + side_pad;
    let side_inner_w = (side.w - side_pad * 2.0).max(88.0);

    // Search bar at top of left sidebar (Ctrl+F focuses & selects all; Esc clears)
    let search_r = Rect::new(side_inner_x, side.y + side_pad, side_inner_w, 30.0);
    let has_search_q = !state.search_inp.text.trim().is_empty();
    let search_style = TextInputStyle {
        bg: Color::white(0.05),
        hover_bg: Color::white(0.075),
        focus_bg: Color::white(0.095),
        border: Color::white(0.095),
        focus_border: Color::rgba(56, 189, 248, 0.55),
        radius: 9.0,
        pad_left: 29.0,
        pad_right: if has_search_q { 24.0 } else { 10.0 },
    };
    let search_act = state.search_inp.draw_styled(
        d2d,
        hits,
        "set_search",
        search_r,
        tr_s("Search settings...", "Cari pengaturan..."),
        false,
        Some(
            TextStyle::default()
                .size(11.0)
                .color(Color::white(0.92))
                .vcenter(),
        ),
        &search_style,
        input,
    );
    d2d.draw_icon(
        IconId::Search,
        Rect::new(search_r.x + 10.0, search_r.center_y() - 5.5, 11.5, 11.5),
        if state.search_inp.focused || has_search_q {
            Color::rgb(56, 189, 248)
        } else {
            Color::white(0.45)
        },
        1.8,
        1.0,
    );
    if has_search_q {
        let clr_r = Rect::new(search_r.right() - 22.0, search_r.center_y() - 8.0, 16.0, 16.0);
        let clr_h = hits.register("set_search_clear", clr_r, CursorKind::Pointer, None, input);
        if clr_h.hovered {
            d2d.fill_circle(clr_r.center_x(), clr_r.center_y(), 7.5, Color::white(0.12));
        }
        d2d.draw_icon(
            IconId::Close,
            Rect::new(clr_r.center_x() - 4.0, clr_r.center_y() - 4.0, 8.0, 8.0),
            Color::white(if clr_h.hovered { 0.92 } else { 0.56 }),
            2.0,
            1.0,
        );
        if clr_h.clicked {
            state.search_inp.clear();
            state.scroll.offset = 0.0;
            state.scroll.target = 0.0;
        }
    }
    if search_act.changed {
        state.scroll.offset = 0.0;
        state.scroll.target = 0.0;
    }

    let search_query = state.search_inp.text.trim().to_string();
    let is_searching = !search_query.is_empty();

    let nav_top_y = search_r.bottom() + 10.0;
    let cur_sec_idx = sec_index(state.section);
    let target_nav_y = nav_top_y + cur_sec_idx as f32 * 34.0;
    if state.nav_indicator_y <= 0.1 {
        state.nav_indicator_y = target_nav_y;
        state.nav_indicator_vel = 0.0;
    } else {
        let dt = input.dt.clamp(0.001, 0.033);
        let force = (target_nav_y - state.nav_indicator_y) * 340.0;
        let damp = state.nav_indicator_vel * 24.0;
        state.nav_indicator_vel += (force - damp) * dt;
        state.nav_indicator_y += state.nav_indicator_vel * dt;
        if (target_nav_y - state.nav_indicator_y).abs() < 0.25 && state.nav_indicator_vel.abs() < 1.0 {
            state.nav_indicator_y = target_nav_y;
            state.nav_indicator_vel = 0.0;
        }
    }
    if !is_searching {
        // Liquid vertical stretch proportional to glide speed
        let stretch = (state.nav_indicator_vel.abs() / 760.0).min(1.0) * 9.0;
        let ind_h = 30.0 + stretch;
        let ind_y = state.nav_indicator_y - stretch * 0.5;
        let ind_r = Rect::new(side_inner_x, ind_y, side_inner_w, ind_h);
        d2d.fill_rounded_rect(ind_r, 9.5, Color::white(0.11));
        if stretch > 0.4 {
            d2d.stroke_rounded_rect(
                ind_r,
                9.5,
                0.9,
                Color::white((stretch / 9.0) * 0.18),
            );
        }
    }

    let mut sy = nav_top_y;
    for (sec, k, icon, label) in sections {
        let r = Rect::new(side_inner_x, sy, side_inner_w, 30.0);
        let h = hits.register(format!("set_sec_{}", k), r, CursorKind::Pointer, None, input);
        let active = !is_searching && state.section == sec;
        if !active && h.hovered {
            d2d.fill_rounded_rect(r, 9.0, Color::white(0.05));
        }
        d2d.draw_icon(
            icon,
            Rect::new(r.x + 10.0, r.center_y() - 6.5, 13.0, 13.0),
            Color::white(if active { 0.96 } else { 0.56 }),
            1.8,
            1.0,
        );
        d2d.draw_text(
            label,
            Rect::new(r.x + 30.0, r.y, r.w - 34.0, r.h),
            &TextStyle::default()
                .size(11.5)
                .medium()
                .color(Color::white(if active { 0.96 } else { 0.58 }))
                .vcenter(),
        );
        if sec == SettingsSection::General && state.update_info.is_some() {
            d2d.fill_circle(r.right() - 10.0, r.center_y(), 3.0, Color::rgb(52, 211, 153));
        }
        if h.clicked && (is_searching || state.section != sec) {
            state.section = sec;
            state.search_inp.clear();
            state.voice_dropdown_open = false;
            state.realtime_voice_dropdown_open = false;
            state.model_dropdown_open = false;
            state.scroll.offset = 0.0;
            state.scroll.target = 0.0;
        }
        sy += 34.0;
    }

    let ver_r = Rect::new(side_inner_x, side.bottom() - side_pad - 22.0, side_inner_w, 22.0);
    let ver_h = hits.register(
        "set_github",
        ver_r,
        CursorKind::Pointer,
        Some("Open SelaBar GitHub repository (github.com/kyyyyraa/SelaBar)".to_string()),
        input,
    );
    if ver_h.hovered {
        d2d.fill_rounded_rect(ver_r, 7.0, Color::white(0.07));
    }
    let ver_col = Color::white(if ver_h.hovered { 0.90 } else { 0.48 });
    d2d.draw_text(
        concat!("SelaBar v", env!("CARGO_PKG_VERSION")),
        Rect::new(ver_r.x + 8.0, ver_r.y, ver_r.w - 24.0, ver_r.h),
        &TextStyle::default()
            .size(10.0)
            .medium()
            .color(ver_col)
            .vcenter()
            .ellipsis(),
    );
    d2d.draw_icon(
        IconId::ExternalLink,
        Rect::new(ver_r.right() - 16.0, ver_r.center_y() - 5.0, 10.0, 10.0),
        Color::white(if ver_h.hovered { 0.85 } else { 0.36 }),
        1.7,
        1.0,
    );
    if ver_h.clicked {
        system::open_url_async(updater::REPO_URL);
    }

    // Right scrollable pane directly on Obsidian dark background.
    // Keep scroll hitbox across full right pane while centering content to a calm max-width
    // so maximized/fullscreen windows never stretch cards or distort proportions.
    let scroll_pane = body.inset(4.0, 4.0);
    let content_w = if standalone {
        (scroll_pane.w - 20.0).clamp(340.0, 660.0)
    } else {
        (scroll_pane.w - 10.0).max(240.0)
    };
    let content_x = if standalone {
        scroll_pane.x + ((scroll_pane.w - content_w - 10.0) * 0.5).max(4.0)
    } else {
        scroll_pane.x
    };
    let inner = Rect::new(content_x, scroll_pane.y, content_w, scroll_pane.h);
    let s_idx = sec_index(state.section);
    if !is_searching {
        if let Some(target_y) = state.pending_scroll_y.take() {
            let max_off = (state.measured_h[s_idx] - scroll_pane.h).max(0.0);
            let clamped = target_y.clamp(0.0, max_off);
            state.scroll.target = clamped;
            state.scroll.offset = clamped;
        }
    }
    state.scroll.update_bounds(scroll_pane.h, state.measured_h[s_idx], input);
    state.scroll.handle_wheel(scroll_pane, false, input);

    d2d.push_clip_rect(scroll_pane);
    hits.push_clip(scroll_pane);
    let start_y = inner.y - state.scroll.offset + 2.0;
    let mut y = start_y;
    let w = content_w;

    if is_searching {
        let results = search_settings_index(&search_query);
        d2d.draw_text(
            tr_s("Search Results", "Hasil Pencarian"),
            Rect::new(inner.x, y, (w - 100.0).max(120.0), 22.0),
            &TextStyle::default()
                .size(15.0)
                .semibold()
                .color(Color::white(0.96))
                .vcenter(),
        );
        let cnt_txt = format!("{} {}", results.len(), tr_s("found", "ditemukan"));
        let cnt_r = Rect::new(inner.x + w - 92.0, y + 2.0, 92.0, 18.0);
        d2d.fill_rounded_rect(cnt_r, 9.0, Color::white(0.06));
        d2d.draw_text(
            &cnt_txt,
            cnt_r,
            &TextStyle::default()
                .size(9.8)
                .medium()
                .color(Color::white(0.62))
                .center()
                .vcenter(),
        );
        y += 30.0;

        if results.is_empty() {
            let empty_r = Rect::new(inner.x, y + 12.0, w, 120.0);
            draw_card_box(d2d, empty_r);
            d2d.draw_icon(
                IconId::Search,
                Rect::new(empty_r.center_x() - 10.0, empty_r.y + 30.0, 20.0, 20.0),
                Color::white(0.28),
                1.6,
                1.0,
            );
            let msg = if is_id {
                format!("Tidak ada pengaturan cocok untuk \"{}\"", search_query)
            } else {
                format!("No settings match \"{}\"", search_query)
            };
            d2d.draw_text(
                &msg,
                Rect::new(empty_r.x + 16.0, empty_r.y + 58.0, empty_r.w - 32.0, 20.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(Color::white(0.72))
                    .center()
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                tr_s(
                    "Try keywords like SOUL.md, Dexter, Realtime, Guide, or API Key",
                    "Coba kata kunci seperti SOUL.md, Dexter, Realtime, Guide, atau API Key",
                ),
                Rect::new(empty_r.x + 16.0, empty_r.y + 80.0, empty_r.w - 32.0, 18.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.42))
                    .center()
                    .vcenter()
                    .ellipsis(),
            );
            y += 144.0;
        } else {
            for item in results {
                let cr = Rect::new(inner.x, y, w, 58.0);
                let h = hits.register(
                    format!("set_sr_{}", item.key),
                    cr,
                    CursorKind::Pointer,
                    None,
                    input,
                );
                d2d.fill_rounded_rect(
                    cr,
                    11.0,
                    Color::white(if h.hovered { 0.068 } else { 0.036 }),
                );
                d2d.stroke_rounded_rect(
                    cr,
                    11.0,
                    1.0,
                    if h.hovered {
                        Color::rgba(56, 189, 248, 0.42)
                    } else {
                        Color::white(0.07)
                    },
                );
                let path_txt = if is_id { item.path_id } else { item.path_en };
                let title_txt = if is_id { item.title_id } else { item.title_en };
                let desc_txt = if is_id { item.desc_id } else { item.desc_en };

                let pill_w = ((path_txt.chars().count() as f32) * 5.8 + 16.0).clamp(72.0, 188.0);
                let pill_r = Rect::new(cr.right() - pill_w - 10.0, cr.y + 10.0, pill_w, 18.0);
                d2d.fill_rounded_rect(pill_r, 9.0, Color::rgba(56, 189, 248, 0.12));
                d2d.stroke_rounded_rect(pill_r, 9.0, 1.0, Color::rgba(56, 189, 248, 0.28));
                d2d.draw_text(
                    path_txt,
                    pill_r.inset(6.0, 0.0),
                    &TextStyle::default()
                        .size(9.2)
                        .medium()
                        .color(Color::rgb(125, 211, 252))
                        .center()
                        .vcenter()
                        .ellipsis(),
                );

                let title_w = (cr.w - pill_w - 30.0).max(100.0);
                d2d.draw_text(
                    title_txt,
                    Rect::new(cr.x + 12.0, cr.y + 9.0, title_w, 19.0),
                    &TextStyle::default()
                        .size(12.2)
                        .semibold()
                        .color(Color::white(0.95))
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_text(
                    desc_txt,
                    Rect::new(cr.x + 12.0, cr.y + 31.0, cr.w - 24.0, 17.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(Color::white(0.48))
                        .vcenter()
                        .ellipsis(),
                );

                if h.clicked {
                    state.section = item.section;
                    if let Some(card) = item.open_assistant_card {
                        state.assistant_card = Some(card);
                    }
                    if let Some(integ) = item.open_integration {
                        state.selected_integration = Some(integ);
                    }
                    if item.key == "ai_gemini" {
                        state.ai_provider_tab = 0;
                    } else if item.key == "ai_openai" {
                        state.ai_provider_tab = 1;
                    } else if item.key == "ai_router" {
                        state.ai_provider_tab = 2;
                    } else if item.key == "dexter_remote" {
                        state.dexter_show_remote = true;
                    }
                    let est_h = state.measured_h[sec_index(item.section)];
                    state.pending_scroll_y = Some(item.approx_y_ratio * est_h);
                    state.search_inp.clear();
                    if hits.focused_input.as_deref() == Some("input:set_search") {
                        hits.focused_input = None;
                        state.search_inp.focused = false;
                    }
                    state.search_highlight_key = Some(item.key.to_string());
                    state.search_highlight_until_ms = input.now_ms + 1_500;
                }
                y += 66.0;
            }
        }

        let search_h = (y - start_y + 16.0).max(scroll_pane.h);
        state.scroll.update_bounds(scroll_pane.h, search_h, input);
        hits.pop_clip();
        d2d.pop_clip_rect();
        state.scroll.draw_v_bar(d2d, scroll_pane, input);
        return;
    }

    if state.section != state.last_section {
        state.last_section = state.section;
        state.section_anim = 0.0;
    }
    if state.section_anim < 1.0 {
        let k = (1.0 - (-15.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
        state.section_anim += (1.0 - state.section_anim) * k;
        if (1.0 - state.section_anim) < 0.004 {
            state.section_anim = 1.0;
        }
    }
    let sec_ease = 1.0 - (1.0 - state.section_anim.clamp(0.0, 1.0)).powi(3);
    let pushed_sec_op = if sec_ease < 0.995 {
        d2d.push_opacity_layer(scroll_pane, sec_ease.max(0.08))
    } else {
        false
    };
    y += (1.0 - sec_ease) * 12.0;

    let page_title = match state.section {
        SettingsSection::Notch => "Notch",
        SettingsSection::Companion => "Companion",
        SettingsSection::Assistant => tr_s("Assistant", "Asisten"),
        SettingsSection::Voice => tr_s("Voice", "Suara"),
        SettingsSection::Integrations => tr_s("Integrations", "Integrasi"),
        SettingsSection::Layout => tr_s("Layout", "Tata Letak"),
        SettingsSection::General => tr_s("General", "Umum"),
    };
    d2d.draw_text(
        page_title,
        Rect::new(inner.x, y, w, 22.0),
        &TextStyle::default()
            .size(15.0)
            .semibold()
            .color(Color::white(0.96))
            .vcenter(),
    );
    y += 28.0;

    match state.section {
        SettingsSection::Notch => {
            y = group_label(d2d, inner.x, y, w, tr_s("Bar Shape", "Bentuk Bar"));
            let shape_gap = 10.0;
            let shape_w = ((w - shape_gap) * 0.5).max(120.0);
            let shape_h = 106.0;
            for (idx, (mode_key, title_txt, sub_txt)) in [
                (
                    "notch",
                    "Notch",
                    tr_s("Flush with top screen edge", "Menempel di tepi atas layar"),
                ),
                (
                    "island",
                    "Dynamic Island",
                    tr_s("Floating capsule + bottom tabs", "Kapsul melayang + tab bawah"),
                ),
            ]
            .iter()
            .enumerate()
            {
                let cx = inner.x + idx as f32 * (shape_w + shape_gap);
                let cr = Rect::new(cx, y, shape_w, shape_h);
                let active = settings.shell_mode == *mode_key;
                let ch = hits.register(
                    format!("set_shape_card_{}", mode_key),
                    cr,
                    CursorKind::Pointer,
                    Some((*sub_txt).to_string()),
                    input,
                );
                d2d.fill_rounded_rect(
                    cr,
                    12.0,
                    if active {
                        Color::white(0.075)
                    } else if ch.hovered {
                        Color::white(0.055)
                    } else {
                        Color::white(0.032)
                    },
                );
                d2d.stroke_rounded_rect(
                    cr,
                    12.0,
                    if active { 1.4 } else { 1.0 },
                    if active {
                        Color::white(0.36)
                    } else if ch.hovered {
                        Color::white(0.16)
                    } else {
                        Color::white(0.07)
                    },
                );

                let prev = Rect::new(cr.x + 10.0, cr.y + 10.0, cr.w - 20.0, 52.0);
                d2d.fill_rounded_rect(prev, 8.0, Color::rgba(22, 24, 32, 0.90));
                d2d.stroke_rounded_rect(prev, 8.0, 1.0, Color::white(0.08));
                if *mode_key == "notch" {
                    let nw = (prev.w * 0.52).clamp(56.0, 96.0);
                    let nr = Rect::new(prev.center_x() - nw * 0.5, prev.y, nw, 20.0);
                    d2d.fill_rounded_rect(nr, 7.0, Color::rgb(9, 9, 12));
                    d2d.fill_rect(Rect::new(nr.x, prev.y, nr.w, 8.0), Color::rgb(9, 9, 12));
                    d2d.fill_circle(nr.x + 11.0, nr.center_y() + 1.0, 3.6, Color::white(0.82));
                    d2d.fill_rounded_rect(
                        Rect::new(nr.right() - 26.0, nr.center_y() - 2.0, 18.0, 5.0),
                        2.5,
                        Color::white(0.38),
                    );
                } else {
                    let iw = (prev.w * 0.50).clamp(54.0, 92.0);
                    let ir = Rect::new(prev.center_x() - iw * 0.5, prev.y + 8.0, iw, 18.0);
                    d2d.fill_rounded_rect(ir, 9.0, Color::rgb(9, 9, 12));
                    d2d.stroke_rounded_rect(ir, 9.0, 1.0, Color::white(0.16));
                    d2d.fill_circle(ir.x + 11.0, ir.center_y(), 3.4, Color::white(0.82));
                    d2d.fill_rounded_rect(
                        Rect::new(ir.right() - 24.0, ir.center_y() - 2.5, 16.0, 5.0),
                        2.5,
                        Color::white(0.42),
                    );
                    let dock = Rect::new(prev.center_x() - 20.0, prev.bottom() - 10.0, 40.0, 6.0);
                    d2d.fill_rounded_rect(dock, 3.0, Color::white(0.16));
                }

                d2d.draw_text(
                    title_txt,
                    Rect::new(cr.x + 12.0, prev.bottom() + 6.0, cr.w - 46.0, 16.0),
                    &TextStyle::default()
                        .size(12.0)
                        .semibold()
                        .color(Color::white(if active { 0.96 } else { 0.82 }))
                        .vcenter(),
                );
                if active {
                    let chk_r = Rect::new(cr.right() - 28.0, prev.bottom() + 6.0, 16.0, 16.0);
                    d2d.fill_circle(chk_r.center_x(), chk_r.center_y(), 7.5, Color::white(0.92));
                    d2d.draw_icon(
                        IconId::Check,
                        Rect::new(chk_r.center_x() - 4.5, chk_r.center_y() - 4.5, 9.0, 9.0),
                        Color::rgb(11, 12, 16),
                        2.4,
                        1.0,
                    );
                }
                d2d.draw_text(
                    sub_txt,
                    Rect::new(cr.x + 12.0, prev.bottom() + 23.0, cr.w - 24.0, 14.0),
                    &TextStyle::default()
                        .size(9.8)
                        .color(Color::white(0.48))
                        .vcenter()
                        .ellipsis(),
                );
                if ch.clicked {
                    patch_str(store, ui, "shellMode", mode_key);
                }
            }
            y += shape_h + 14.0;

            y = group_label(d2d, inner.x, y, w, tr_s("Appearance & Clock", "Tampilan & Jam"));
            draw_card_box(d2d, Rect::new(inner.x, y, w, 176.0));
            d2d.draw_text(
                tr_s("Notch Size", "Ukuran Notch"),
                Rect::new(inner.x + 12.0, y, 130.0, 40.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            if let Some(sz) = draw_segmented(
                d2d,
                hits,
                "set_notch_size",
                Rect::new(inner.x + w - 208.0, y + 7.0, 196.0, 26.0),
                &[
                    ("small", tr_s("Small", "Kecil")),
                    ("default", "Normal"),
                    ("large", tr_s("Large", "Besar")),
                ],
                &settings.notch_size,
                None,
                input,
            ) {
                let next_scale = match sz.as_str() {
                    "small" => 0.86,
                    "large" => 1.14,
                    _ => 1.0,
                };
                display::set_notch_ui_scale(next_scale);
                patch_str(store, ui, "notchSize", &sz);
                display::sync_notch_window(ui.get_hwnd(), store);
            }
            y += 40.0;
            d2d.draw_line(
                inner.x + 12.0,
                y,
                inner.x + w - 12.0,
                y,
                1.0,
                Color::white(0.06),
            );
            d2d.draw_text(
                tr_s("Clock Format", "Format Jam"),
                Rect::new(inner.x + 12.0, y + 6.0, 190.0, 18.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            d2d.draw_text(
                tr_s("24-Hour (21:30) · 12-Hour (9:30 PM)", "24 Jam (21:30) · 12 Jam (9:30 PM)"),
                Rect::new(inner.x + 12.0, y + 25.0, (w - 196.0).max(120.0), 16.0),
                &TextStyle::default().size(10.0).color(Color::white(0.48)).vcenter().ellipsis(),
            );
            if let Some(tf) = draw_segmented(
                d2d,
                hits,
                "set_time_format",
                Rect::new(inner.x + w - 172.0, y + 11.0, 160.0, 26.0),
                &[("24h", "24h"), ("12h", "12h")],
                &settings.time_format,
                None,
                input,
            ) {
                patch_str(store, ui, "timeFormat", &tf);
            }
            y += 48.0;
            d2d.draw_line(
                inner.x + 12.0,
                y,
                inner.x + w - 12.0,
                y,
                1.0,
                Color::white(0.06),
            );
            d2d.draw_text(
                tr_s("Language", "Bahasa"),
                Rect::new(inner.x + 12.0, y, 150.0, 40.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            if let Some(lang) = draw_segmented(
                d2d,
                hits,
                "set_ui_lang",
                Rect::new(inner.x + w - 184.0, y + 7.0, 172.0, 26.0),
                &[("en", "English"), ("id", "Indonesia")],
                &settings.ui_language,
                None,
                input,
            ) {
                patch_str(store, ui, "uiLanguage", &lang);
            }
            y += 40.0;
            d2d.draw_line(
                inner.x + 12.0,
                y,
                inner.x + w - 12.0,
                y,
                1.0,
                Color::white(0.06),
            );
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_two_finger_swipe",
                Rect::new(inner.x, y, w, 48.0),
                tr_s("2-Finger Tab Swipe", "Swipe 2 Jari Ganti Tab"),
                Some(tr_s(
                    "Slide two fingers horizontally on trackpad to switch notch tabs",
                    "Geser 2 jari di trackpad untuk pindah tab notch",
                )),
                settings.two_finger_swipe,
                false,
                input,
            ) {
                patch_bool(store, ui, "twoFingerSwipe", v);
            }
            y += 48.0 + 14.0;

            let active_cards = settings.active_home_card_count();
            let at_card_limit = active_cards >= 4;
            d2d.draw_text(
                tr_s("Home cards", "Kartu Home"),
                Rect::new(inner.x + 2.0, y, w - 110.0, 16.0),
                &TextStyle::default().size(11.0).medium().color(Color::white(0.45)),
            );
            let cnt_lbl = format!("{}/4 {}", active_cards, tr_s("active", "aktif"));
            let cnt_r = Rect::new(inner.x + w - 84.0, y - 1.0, 84.0, 18.0);
            d2d.fill_rounded_rect(
                cnt_r,
                9.0,
                if at_card_limit {
                    Color::white(0.11)
                } else {
                    Color::white(0.06)
                },
            );
            d2d.draw_text(
                &cnt_lbl,
                cnt_r,
                &TextStyle::default()
                    .size(9.5)
                    .semibold()
                    .color(if at_card_limit {
                        Color::rgb(226, 184, 114)
                    } else {
                        Color::white(0.62)
                    })
                    .center()
                    .vcenter(),
            );
            y += 21.0;

            let limit_hint = tr_s(
                "Max 4 cards active — turn off one card first",
                "Maks. 4 kartu aktif — matikan 1 kartu lain dulu",
            );
            let card_rows: [(&str, &str, &str, Option<&str>, bool); 5] = [
                ("av", "showAvatar", "Companion", None, settings.show_avatar),
                ("mus", "showMusic", "Now playing", None, settings.show_music),
                ("tsk", "showTasks", "Tasks", None, settings.show_tasks),
                (
                    "sta",
                    "showStatus",
                    "Status",
                    Some("Mic, camera, battery and PC usage"),
                    settings.show_status,
                ),
                (
                    "aiu",
                    "showAiUsage",
                    "AI usage",
                    Some("Concentric ring · Gemini/AGY, GPT/Codex & Claude"),
                    settings.show_ai_usage,
                ),
            ];
            let card_h: f32 = card_rows
                .iter()
                .map(|(_, _, _, det, cur)| {
                    if det.is_some() || (!cur && at_card_limit) {
                        48.0
                    } else {
                        38.0
                    }
                })
                .sum();
            let card_r = Rect::new(inner.x, y, w, card_h);
            draw_card_box(d2d, card_r);

            for (i, (id, key, lbl, detail, cur)) in card_rows.iter().enumerate() {
                let locked = !*cur && at_card_limit;
                let eff_detail = if locked { Some(limit_hint) } else { *detail };
                let rh = if eff_detail.is_some() { 48.0 } else { 38.0 };
                let row_r = Rect::new(inner.x, y, w, rh);
                if i > 0 {
                    d2d.draw_line(row_r.x + 12.0, row_r.y, row_r.right() - 12.0, row_r.y, 1.0, Color::white(0.06));
                }
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    &format!("set_card_{}", id),
                    row_r,
                    lbl,
                    eff_detail,
                    *cur,
                    locked,
                    input,
                ) {
                    if !v || settings.active_home_card_count() < 4 {
                        patch_bool(store, ui, key, v);
                    }
                }
                y += rh;
            }
            y += 14.0;

            d2d.draw_text(
                tr_s("AI CLI Usage (Auto-Detect Plan)", "AI CLI Usage (Deteksi Paket Otomatis)"),
                Rect::new(inner.x + 2.0, y, w - 76.0, 16.0),
                &TextStyle::default().size(11.0).medium().color(Color::white(0.45)),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_ai_usage_refresh",
                Rect::new(inner.x + w - 72.0, y - 2.0, 72.0, 20.0),
                "Refresh",
                false,
                None,
                input,
            ) {
                let u = ui.clone();
                rt.spawn(async move {
                    let items = ai_usage::collect_ai_usage_fresh().await;
                    u.send(UiEvent::AiLimitsUpdated(items));
                });
            }
            y += 22.0;

            let rows: Vec<(&str, &str, String, bool)> = if ai_limits.is_empty() {
                vec![
                    ("agy", "Gemini / Antigravity (AGY)", "Scanning local quota...".to_string(), false),
                    ("codex", "OpenAI GPT / Codex CLI", "Scanning local quota...".to_string(), false),
                    ("claude", "Claude Code", "Scanning local quota...".to_string(), false),
                ]
            } else {
                ai_limits
                    .iter()
                    .map(|item| {
                        let pname = match item.id.as_str() {
                            "agy" => "Gemini / Antigravity (AGY)",
                            "codex" => "OpenAI GPT / Codex CLI",
                            "claude" => "Claude Code",
                            _ => item.label.as_str(),
                        };
                        (
                            item.id.as_str(),
                            pname,
                            if item.detail.is_empty() {
                                item.plan_label.clone()
                            } else {
                                item.detail.clone()
                            },
                            item.installed,
                        )
                    })
                    .collect()
            };
            let cli_h = rows.len() as f32 * 48.0;
            draw_card_box(d2d, Rect::new(inner.x, y, w, cli_h));
            for (i, (pid, pname, detail, is_installed)) in rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 48.0);
                if i > 0 {
                    d2d.draw_line(
                        row_r.x + 12.0,
                        row_r.y,
                        row_r.right() - 12.0,
                        row_r.y,
                        1.0,
                        Color::white(0.06),
                    );
                }
                let brand_icon = match *pid {
                    "claude" => IconId::LogoClaude,
                    "codex" => IconId::LogoOpenAi,
                    _ => IconId::LogoAntigravity,
                };
                let visible = !settings.hidden_limits.iter().any(|h| h == pid);
                let dis = !*is_installed;
                let h = hits.register(
                    format!("set_cli_{}", pid),
                    row_r,
                    if dis { CursorKind::Arrow } else { CursorKind::Pointer },
                    None,
                    input,
                );
                if h.hovered && !dis {
                    d2d.fill_rounded_rect(row_r.inset(2.0, 2.0), 8.0, Color::white(0.03));
                }
                let badge_r = Rect::new(row_r.x + 12.0, row_r.center_y() - 12.0, 24.0, 24.0);
                d2d.fill_rounded_rect(badge_r, 7.0, Color::white(if dis { 0.04 } else { 0.07 }));
                d2d.stroke_rounded_rect(badge_r, 7.0, 1.0, Color::white(0.08));
                d2d.draw_icon(
                    brand_icon,
                    badge_r.inset(4.5, 4.5),
                    Color::white(if dis { 0.38 } else { 0.90 }),
                    1.6,
                    1.0,
                );
                let tx = badge_r.right() + 10.0;
                let tw = (row_r.w - 46.0 - 54.0).max(80.0);
                d2d.draw_text(
                    pname,
                    Rect::new(tx, row_r.y + 7.0, tw, 17.0),
                    &TextStyle::default()
                        .size(12.0)
                        .medium()
                        .color(Color::white(if dis { 0.45 } else { 0.92 }))
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_text(
                    detail.as_str(),
                    Rect::new(tx, row_r.y + 24.0, tw, 15.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(Color::white(0.42))
                        .vcenter()
                        .ellipsis(),
                );
                let checked = visible && *is_installed;
                let sw_r = Rect::new(row_r.right() - 42.0, row_r.center_y() - 9.0, 30.0, 18.0);
                draw_switch_visual(d2d, hits, &format!("set_cli_{}", pid), sw_r, checked, h.hovered, dis);
                if h.clicked && !dis {
                    let next_vis = !checked;
                    let mut next = settings.hidden_limits.clone();
                    if next_vis {
                        next.retain(|h| h != pid);
                    } else if !next.iter().any(|h| h == pid) {
                        next.push((*pid).to_string());
                    }
                    let mut m = Map::new();
                    m.insert("hiddenLimits".to_string(), Value::from(next));
                    store.patch_settings(Some(ui), m);
                }
                y += 48.0;
            }
            y += 14.0;

            y = group_label(d2d, inner.x, y, w, "Closed notch");
            let closed_rows: [(&str, &str, &str, &str, bool); 2] = [
                (
                    "set_closed_lyr",
                    "lyricsOnClosed",
                    "Lyrics on closed notch",
                    "Current lyric line replaces the clock while music plays",
                    settings.lyrics_on_closed,
                ),
                (
                    "set_cap_ss",
                    "catchScreenshots",
                    "Open on screenshot",
                    "Catch new screenshots into the notch",
                    settings.catch_screenshots,
                ),
            ];
            let closed_h = closed_rows.len() as f32 * 48.0;
            draw_card_box(d2d, Rect::new(inner.x, y, w, closed_h));
            for (i, (hit_id, key, lbl, detail, cur)) in closed_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 48.0);
                if i > 0 {
                    d2d.draw_line(row_r.x + 12.0, row_r.y, row_r.right() - 12.0, row_r.y, 1.0, Color::white(0.06));
                }
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    hit_id,
                    row_r,
                    lbl,
                    Some(*detail),
                    *cur,
                    false,
                    input,
                ) {
                    patch_bool(store, ui, key, v);
                    if *key == "lyricsOnClosed" {
                        store.set(Some(ui), "lyricsOnClosed", Value::Bool(v));
                    }
                }
                y += 48.0;
            }
        }

        SettingsSection::Companion => {
            // Single grouped card: Character strip, Mode, Auto Sleep, Focus length
            let char_h = 68.0;
            let mode_h = 40.0;
            let sleep_h = 40.0;
            let dur_h = 40.0;
            let photo_row_h = if settings.avatar == "photo" { 38.0 } else { 0.0 };
            let card_h = char_h + mode_h + sleep_h + dur_h + photo_row_h;
            draw_card_box(d2d, Rect::new(inner.x, y, w, card_h));

            // 1. Character circular row matching Foto 1
            d2d.draw_text(
                "Character",
                Rect::new(inner.x + 12.0, y + 6.0, w - 24.0, 18.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            let species = [
                ("ghost", "Ghost"),
                ("cat", "Cat"),
                ("blob", "Blob"),
                ("clover", "Clover"),
                ("droid", "Droid"),
                ("alien", "Alien"),
                ("cloud", "Cloud"),
            ];
            let mut ax = inner.x + 10.0;
            let ay = y + 29.0;
            for (id, lbl) in species {
                let cell = Rect::new(ax, ay, 32.0, 32.0);
                let act = settings.avatar == id;
                let h = hits.register(
                    format!("set_av_{}", id),
                    cell,
                    CursorKind::Pointer,
                    Some(format!("Switch character to {}", lbl)),
                    input,
                );
                if act {
                    d2d.fill_circle(cell.center_x(), cell.center_y(), 16.0, Color::white(0.14));
                } else if h.hovered {
                    d2d.fill_circle(cell.center_x(), cell.center_y(), 16.0, Color::white(0.07));
                }
                let vis_r = Rect::new(cell.center_x() - 12.0, cell.center_y() - 12.0, 24.0, 24.0);
                let alpha = if act || h.hovered { 1.0 } else { 0.58 };
                comp_renderer.draw_visual_alpha(
                    d2d,
                    vis_r,
                    22.0,
                    id,
                    avatar_hex(id),
                    custom_photo,
                    input.now_ms,
                    alpha,
                );
                if h.clicked {
                    patch_str(store, ui, "avatar", id);
                }
                ax += 35.0;
            }
            // 8th custom photo circle button (Foto 1)
            let p_cell = Rect::new(ax, ay, 32.0, 32.0);
            let p_act = settings.avatar == "photo";
            let ph = hits.register(
                "set_av_photo",
                p_cell,
                CursorKind::Pointer,
                Some("Use custom photo".to_string()),
                input,
            );
            if p_act {
                d2d.fill_circle(p_cell.center_x(), p_cell.center_y(), 16.0, Color::white(0.14));
            } else if ph.hovered {
                d2d.fill_circle(p_cell.center_x(), p_cell.center_y(), 16.0, Color::white(0.07));
            }
            if !custom_photo.is_empty() {
                let img_r = Rect::new(p_cell.center_x() - 11.0, p_cell.center_y() - 11.0, 22.0, 22.0);
                d2d.draw_image(custom_photo, img_r, 11.0, if p_act || ph.hovered { 1.0 } else { 0.65 }, true);
            } else {
                d2d.draw_icon(
                    IconId::Image,
                    Rect::new(p_cell.center_x() - 7.5, p_cell.center_y() - 7.5, 15.0, 15.0),
                    Color::white(if ph.hovered { 0.94 } else { 0.68 }),
                    1.8,
                    1.0,
                );
            }
            if ph.clicked {
                if !custom_photo.is_empty() && !p_act {
                    patch_str(store, ui, "avatar", "photo");
                } else {
                    patch_str(store, ui, "avatar", "photo");
                    pick_photo_bg(ui.get_hwnd(), ui);
                }
            }
            y += char_h;

            if settings.avatar == "photo" {
                d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
                d2d.draw_text(
                    "Custom photo",
                    Rect::new(inner.x + 12.0, y, w - 140.0, photo_row_h),
                    &TextStyle::default().size(12.0).color(Color::white(0.88)).vcenter(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_pick_photo",
                    Rect::new(inner.x + w - 122.0, y + 7.0, 110.0, 24.0),
                    if custom_photo.is_empty() { "Choose Photo..." } else { "Change Photo..." },
                    false,
                    Some(accent),
                    input,
                ) {
                    pick_photo_bg(ui.get_hwnd(), ui);
                }
                y += photo_row_h;
            }

            // 2. Mode segmented row
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Mode",
                Rect::new(inner.x + 12.0, y, 120.0, mode_h),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            if let Some(m) = draw_segmented(
                d2d,
                hits,
                "set_cmode",
                Rect::new(inner.x + w - 248.0, y + 7.0, 236.0, 26.0),
                &[
                    ("time", "Time"),
                    ("focus", "Focus"),
                    ("calendar", "Calendar"),
                    ("sleep", "Sleep"),
                ],
                &settings.companion_mode,
                None,
                input,
            ) {
                patch_str(store, ui, "companionMode", &m);
            }
            y += mode_h;

            // 2b. Auto Sleep segmented row
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Auto Sleep",
                Rect::new(inner.x + 12.0, y, 120.0, sleep_h),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            let sleep_val = match settings.companion_sleeps.as_str() {
                "time" => "night",
                other => other,
            };
            if let Some(slp) = draw_segmented(
                d2d,
                hits,
                "set_csleep",
                Rect::new(inner.x + w - 248.0, y + 7.0, 236.0, 26.0),
                &[
                    ("auto", "Auto"),
                    ("night", "22:00+"),
                    ("idle", "Idle"),
                    ("never", "Off"),
                ],
                sleep_val,
                None,
                input,
            ) {
                patch_str(store, ui, "companionSleeps", &slp);
            }
            y += sleep_h;

            // 3. Focus duration segmented row
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Focus duration",
                Rect::new(inner.x + 12.0, y, 140.0, dur_h),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            let cur_min_s = settings.focus_minutes.to_string();
            if let Some(chosen) = draw_segmented(
                d2d,
                hits,
                "set_fmin",
                Rect::new(inner.x + w - 196.0, y + 7.0, 184.0, 26.0),
                &[("15", "15m"), ("25", "25m"), ("45", "45m"), ("60", "60m")],
                &cur_min_s,
                None,
                input,
            ) {
                if let Ok(mins) = chosen.parse::<i32>() {
                    let mut m = Map::new();
                    m.insert("focusMinutes".to_string(), Value::from(mins));
                    store.patch_settings(Some(ui), m);
                }
            }
            y += dur_h + 14.0;

            // 4. Weather inside Companion + Multi-City Picker (Apple Weather Style)
            y = group_label(d2d, inner.x, y, w, tr_s("Weather", "Cuaca"));
            let w_toggle_h = 48.0;
            let is_id = settings.is_id();
            let q_trim = state.weather_loc_inp.text.trim().to_string();
            let saved_cnt = 1 + settings.weather_saved_cities.len();
            let loc_body_h = if !settings.show_weather {
                0.0
            } else if !q_trim.is_empty() {
                if !state.weather_search_results.is_empty() {
                    (state.weather_search_results.len() as f32) * 42.0 - 6.0
                } else {
                    38.0
                }
            } else {
                (saved_cnt as f32) * 66.0 + (saved_cnt.saturating_sub(1) as f32) * 8.0
            };
            let w_msg_h = if settings.show_weather && !state.weather_msg.is_empty() {
                18.0
            } else {
                0.0
            };
            let w_loc_h = if settings.show_weather {
                50.0 + loc_body_h + 12.0 + w_msg_h
            } else {
                0.0
            };
            draw_card_box(d2d, Rect::new(inner.x, y, w, w_toggle_h + w_loc_h));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_weather_show",
                Rect::new(inner.x, y, w, w_toggle_h),
                tr_s("Weather in Companion card", "Cuaca di kartu Companion"),
                Some(tr_s(
                    "Show temp next to clock (click pill for hourly forecast)",
                    "Tampilkan suhu di kartu jam (klik untuk ramalan per jam)",
                )),
                settings.show_weather,
                false,
                input,
            ) {
                patch_bool(store, ui, "showWeather", v);
            }
            y += w_toggle_h;

            if settings.show_weather {
                d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
                let cx = inner.x + 12.0;
                let cw = w - 24.0;
                let search_r = Rect::new(cx, y + 10.0, cw, 30.0);
                let mut s_style = TextInputStyle::capsule(30.0);
                s_style.pad_left = 30.0;
                s_style.pad_right = if q_trim.is_empty() { 14.0 } else { 30.0 };
                let s_act = state.weather_loc_inp.draw_styled(
                    d2d,
                    hits,
                    "set_weather_loc",
                    search_r,
                    tr_s("Search city to add...", "Search · Cari & tambah kota..."),
                    false,
                    Some(TextStyle::default().size(11.5).color(Color::white(0.92)).vcenter().nowrap()),
                    &s_style,
                    input,
                );
                d2d.draw_icon(
                    IconId::Search,
                    Rect::new(search_r.x + 10.0, search_r.center_y() - 6.5, 13.0, 13.0),
                    Color::white(0.46),
                    1.9,
                    1.0,
                );
                if !q_trim.is_empty() {
                    let clr_r = Rect::new(search_r.right() - 24.0, search_r.center_y() - 9.0, 18.0, 18.0);
                    if draw_icon_btn(
                        d2d,
                        hits,
                        "set_weather_search_clr",
                        clr_r,
                        IconId::Close,
                        10.5,
                        Color::white(0.58),
                        Color::white(0.12),
                        Some(tr_s("Clear search", "Hapus pencarian")),
                        input,
                    ) {
                        state.weather_loc_inp.clear();
                        state.weather_search_results.clear();
                        state.weather_search_last_q.clear();
                        state.weather_search_dirty_ms = None;
                        state.weather_search_busy = false;
                    }
                }

                if s_act.changed {
                    let q_now = state.weather_loc_inp.text.trim().to_string();
                    state.weather_msg.clear();
                    if q_now.is_empty() {
                        state.weather_search_results.clear();
                        state.weather_search_last_q.clear();
                        state.weather_search_dirty_ms = None;
                        state.weather_search_busy = false;
                    } else {
                        state.weather_search_dirty_ms = Some(input.now_ms);
                    }
                }
                let q_now_trim = state.weather_loc_inp.text.trim().to_string();
                if q_now_trim.chars().count() >= 2 && !state.weather_search_busy {
                    let debounced = state
                        .weather_search_dirty_ms
                        .is_some_and(|t0| input.now_ms.saturating_sub(t0) >= 320);
                    if (s_act.submitted || debounced) && q_now_trim != state.weather_search_last_q {
                        state.weather_search_dirty_ms = None;
                        state.weather_search_last_q = q_now_trim.clone();
                        state.weather_search_busy = true;
                        let u = ui.clone();
                        let q_send = q_now_trim.clone();
                        rt.spawn(async move {
                            let (results, error) =
                                match crate::backend::web::search_weather_cities(&q_send, is_id).await {
                                    Ok(list) => (list, String::new()),
                                    Err(e) => (Vec::new(), e),
                                };
                            u.send(UiEvent::WeatherCitySearchResult {
                                query: q_send,
                                results,
                                error,
                            });
                        });
                    }
                }

                let mut cy = y + 50.0;
                let mut pick_cand: Option<WeatherGeoCandidate> = None;
                if !q_now_trim.is_empty() {
                    if state.weather_search_busy && state.weather_search_results.is_empty() {
                        d2d.draw_text(
                            tr_s("Searching cities...", "Mencari kota..."),
                            Rect::new(cx, cy, cw, 34.0),
                            &TextStyle::default().size(11.0).color(Color::white(0.55)).center().vcenter(),
                        );
                    } else if state.weather_search_results.is_empty() {
                        let msg = if q_now_trim.chars().count() < 2 {
                            tr_s("Type at least 2 characters", "Ketik minimal 2 huruf")
                        } else {
                            tr_s("No matching cities found", "Kota tidak ditemukan")
                        };
                        d2d.draw_text(
                            msg,
                            Rect::new(cx, cy, cw, 34.0),
                            &TextStyle::default().size(11.0).color(Color::white(0.46)).center().vcenter(),
                        );
                    } else {
                        for (idx, cand) in state.weather_search_results.iter().enumerate() {
                            let cr = Rect::new(cx, cy, cw, 36.0);
                            let ch = hits.register(
                                format!("set_wsearch_res_{}", idx),
                                cr,
                                CursorKind::Pointer,
                                Some(tr_s("Add & select city", "Tambah & aktifkan kota").to_string()),
                                input,
                            );
                            d2d.fill_rounded_rect(
                                cr,
                                10.0,
                                Color::white(if ch.hovered { 0.11 } else { 0.055 }),
                            );
                            d2d.stroke_rounded_rect(
                                cr,
                                10.0,
                                1.0,
                                Color::white(if ch.hovered { 0.22 } else { 0.08 }),
                            );
                            let sub = [cand.admin.as_str(), cand.country.as_str()]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(", ");
                            d2d.draw_text(
                                &cand.name,
                                Rect::new(cr.x + 12.0, cr.y + 3.0, cr.w - 42.0, 16.0),
                                &TextStyle::default()
                                    .size(11.5)
                                    .semibold()
                                    .color(Color::white(0.95))
                                    .vcenter()
                                    .ellipsis(),
                            );
                            d2d.draw_text(
                                &sub,
                                Rect::new(cr.x + 12.0, cr.y + 19.0, cr.w - 42.0, 13.0),
                                &TextStyle::default()
                                    .size(9.5)
                                    .color(Color::white(0.50))
                                    .vcenter()
                                    .ellipsis(),
                            );
                            d2d.draw_icon(
                                IconId::Plus,
                                Rect::new(cr.right() - 26.0, cr.center_y() - 6.0, 12.0, 12.0),
                                Color::white(if ch.hovered { 0.96 } else { 0.56 }),
                                2.0,
                                1.0,
                            );
                            if ch.clicked {
                                pick_cand = Some(cand.clone());
                            }
                            cy += 42.0;
                        }
                        if s_act.submitted && pick_cand.is_none() {
                            if let Some(first) = state.weather_search_results.first() {
                                pick_cand = Some(first.clone());
                            }
                        }
                    }
                } else {
                    let active_loc = settings.weather_location.trim();
                    let active_clean = clean_city_name(active_loc);
                    let my_snap = weather_cache
                        .get("")
                        .cloned()
                        .or_else(|| weather.filter(|w| w.auto_detected && w.error.is_empty()).cloned());
                    let mut city_rows: Vec<(String, String, Option<WeatherSnapshot>, bool)> = Vec::new();
                    city_rows.push((
                        String::new(),
                        tr(is_id, "My Location", "Lokasi Saya").to_string(),
                        my_snap,
                        active_loc.is_empty(),
                    ));
                    for c in &settings.weather_saved_cities {
                        let c_clean = clean_city_name(c);
                        let ck = c.trim().to_lowercase();
                        let snap = weather_cache
                            .get(&ck)
                            .or_else(|| weather_cache.get(&c_clean.to_lowercase()))
                            .cloned()
                            .or_else(|| {
                                weather
                                    .filter(|w| {
                                        w.error.is_empty()
                                            && clean_city_name(&w.city).eq_ignore_ascii_case(&c_clean)
                                    })
                                    .cloned()
                            });
                        let is_sel = !active_clean.is_empty() && active_clean.eq_ignore_ascii_case(&c_clean);
                        city_rows.push((c.clone(), c_clean, snap, is_sel));
                    }

                    let mut next_loc_patch: Option<String> = None;
                    let mut remove_city_idx: Option<usize> = None;
                    for (idx, (raw_key, title, snap_opt, is_active)) in city_rows.iter().enumerate() {
                        let cr = Rect::new(cx, cy, cw, 66.0);
                        let (top_c, bot_c) = snap_opt
                            .as_ref()
                            .filter(|w| w.error.is_empty())
                            .map(|w| weather_card_gradient(w.weather_code, w.is_day))
                            .unwrap_or((Color::rgb(52, 68, 92), Color::rgb(82, 98, 122)));
                        d2d.fill_linear_rounded_rect(
                            cr,
                            14.0,
                            (cr.x, cr.y),
                            (cr.right(), cr.bottom()),
                            &[(0.0, top_c), (1.0, bot_c)],
                        );
                        let hovered = cr.contains(input.mouse_x, input.mouse_y);
                        if *is_active {
                            d2d.stroke_rounded_rect(cr, 14.0, 2.0, Color::rgb(37, 150, 255));
                        } else if hovered {
                            d2d.stroke_rounded_rect(cr, 14.0, 1.1, Color::white(0.32));
                        } else {
                            d2d.stroke_rounded_rect(cr, 14.0, 1.0, Color::white(0.10));
                        }

                        let mut del_clicked = false;
                        if idx > 0 && hovered {
                            let dr = Rect::new(cr.right() - 22.0, cr.y + 5.0, 17.0, 17.0);
                            d2d.fill_circle(dr.center_x(), dr.center_y(), 8.0, Color::rgba(0, 0, 0, 0.42));
                            if draw_icon_btn(
                                d2d,
                                hits,
                                &format!("set_wcity_del_{}", idx),
                                dr,
                                IconId::Close,
                                9.5,
                                Color::white(0.90),
                                Color::rgba(239, 68, 68, 0.58),
                                Some(tr_s("Remove city", "Hapus kota")),
                                input,
                            ) {
                                del_clicked = true;
                                remove_city_idx = Some(idx - 1);
                            }
                        }

                        let body_hit = if !del_clicked {
                            hits.register(
                                format!("set_wcity_{}", idx),
                                cr,
                                CursorKind::Pointer,
                                Some(if *is_active {
                                    tr_s("Active city", "Kota aktif").to_string()
                                } else {
                                    tr_s("Switch to this city", "Pakai kota ini").to_string()
                                }),
                                input,
                            )
                        } else {
                            crate::ui::widgets::HitResult::default()
                        };

                        let left_w = (cr.w - 86.0).max(90.0);
                        d2d.draw_text(
                            title,
                            Rect::new(cr.x + 14.0, cr.y + 7.0, left_w, 18.0),
                            &TextStyle::default()
                                .size(13.5)
                                .bold()
                                .color(Color::white(0.98))
                                .vcenter()
                                .ellipsis(),
                        );
                        if idx == 0 {
                            let sub_city = snap_opt
                                .as_ref()
                                .filter(|w| w.error.is_empty() && !w.city.is_empty())
                                .map(|w| clean_city_name(&w.city))
                                .unwrap_or_else(|| tr_s("Detecting...", "Mendeteksi...").to_string());
                            d2d.draw_text(
                                &sub_city,
                                Rect::new(cr.x + 14.0, cr.y + 25.0, left_w, 14.0),
                                &TextStyle::default()
                                    .size(10.8)
                                    .medium()
                                    .color(Color::white(0.86))
                                    .vcenter()
                                    .ellipsis(),
                            );
                        }
                        let cond_txt = snap_opt
                            .as_ref()
                            .filter(|w| w.error.is_empty())
                            .map(|w| w.condition.as_str())
                            .unwrap_or_else(|| tr_s("Updating...", "Memuat..."));
                        d2d.draw_text(
                            cond_txt,
                            Rect::new(cr.x + 14.0, cr.bottom() - 21.0, left_w, 14.0),
                            &TextStyle::default()
                                .size(10.5)
                                .color(Color::white(0.84))
                                .vcenter()
                                .ellipsis(),
                        );

                        let t_str = snap_opt
                            .as_ref()
                            .filter(|w| w.error.is_empty())
                            .map(|w| format!("{}°", w.temp_c.round() as i32))
                            .unwrap_or_else(|| "--°".to_string());
                        d2d.draw_text(
                            &t_str,
                            Rect::new(cr.right() - 80.0, cr.y + 4.0, 66.0, cr.h - 8.0),
                            &TextStyle::default()
                                .size(29.0)
                                .color(Color::white(0.98))
                                .right()
                                .vcenter()
                                .nowrap(),
                        );

                        if body_hit.clicked && !del_clicked && !*is_active {
                            next_loc_patch = Some(raw_key.clone());
                        }
                        cy += 74.0;
                    }

                    if let Some(rm_i) = remove_city_idx {
                        let mut next_cities = settings.weather_saved_cities.clone();
                        if rm_i < next_cities.len() {
                            let removed = next_cities.remove(rm_i);
                            let mut m = Map::new();
                            m.insert("weatherSavedCities".to_string(), Value::from(next_cities));
                            if clean_city_name(&settings.weather_location)
                                .eq_ignore_ascii_case(&clean_city_name(&removed))
                            {
                                m.insert("weatherLocation".to_string(), Value::String(String::new()));
                            }
                            store.patch_settings(Some(ui), m);
                            state.weather_msg = format!(
                                "{}: {}",
                                tr_s("Removed", "Dihapus"),
                                clean_city_name(&removed)
                            );
                        }
                    } else if let Some(loc_key) = next_loc_patch {
                        let ck = loc_key.trim().to_lowercase();
                        if let Some(cached) = weather_cache.get(&ck).cloned() {
                            ui.send(UiEvent::WeatherUpdated(cached));
                        }
                        state.weather_msg = if loc_key.is_empty() {
                            tr_s("Switched to My Location", "Memakai Lokasi Saya").to_string()
                        } else {
                            format!("{}: {}", tr_s("Active city", "Kota aktif"), loc_key)
                        };
                        patch_str(store, ui, "weatherLocation", &loc_key);
                    }
                }

                if let Some(cand) = pick_cand {
                    let mut next_cities = settings.weather_saved_cities.clone();
                    if !next_cities.iter().any(|c| c.eq_ignore_ascii_case(&cand.name)) {
                        next_cities.push(cand.name.clone());
                        if next_cities.len() > 8 {
                            next_cities.truncate(8);
                        }
                    }
                    let mut m = Map::new();
                    m.insert("weatherSavedCities".to_string(), Value::from(next_cities));
                    m.insert("weatherLocation".to_string(), Value::String(cand.name.clone()));
                    store.patch_settings(Some(ui), m);
                    state.weather_msg = format!(
                        "{}: {}",
                        tr_s("Added", "Ditambahkan"),
                        cand.name
                    );
                    state.weather_loc_inp.clear();
                    state.weather_search_results.clear();
                    state.weather_search_last_q.clear();
                    state.weather_search_dirty_ms = None;
                    let u = ui.clone();
                    let c_name = cand.name.clone();
                    let lat = cand.lat;
                    let lon = cand.lon;
                    rt.spawn(async move {
                        if let Ok(snap) = crate::backend::web::fetch_weather_snapshot_by_coords(
                            lat,
                            lon,
                            c_name.clone(),
                            false,
                            is_id,
                        )
                        .await
                        {
                            u.send(UiEvent::WeatherCitySnapshot {
                                key: c_name.to_lowercase(),
                                snapshot: snap.clone(),
                            });
                            u.send(UiEvent::WeatherUpdated(snap));
                        }
                    });
                }

                if !state.weather_msg.is_empty() {
                    d2d.draw_text(
                        &state.weather_msg,
                        Rect::new(cx, y + w_loc_h - 20.0, cw, 14.0),
                        &TextStyle::default().size(9.5).color(accent).vcenter().ellipsis(),
                    );
                }
                y += w_loc_h;
            }
            y += 14.0;
        }

        SettingsSection::Assistant => {
            if state.model_dropdown_open && input.keys.iter().any(|k| k.vk == VK_ESCAPE) {
                state.model_dropdown_open = false;
            }
            if state.soul_date_str.is_empty() {
                state.soul_date_str = format_mm_dd_yy_from_meta(&store.soul_md_path());
            }

            // 1. Two Organic Mesh Gradient Cards side-by-side: SOUL & MEMORY (collapsed until clicked)
            let card_gap = 12.0;
            let card_w = ((w - card_gap) * 0.5).max(130.0);
            let card_h = 132.0;
            let soul_r = Rect::new(inner.x, y, card_w, card_h);
            let mem_r = Rect::new(soul_r.right() + card_gap, y, card_w, card_h);

            let soul_h = hits.register(
                "set_asst_card_soul",
                soul_r,
                CursorKind::Pointer,
                Some("Klik untuk buka / tutup editor SOUL.md".to_string()),
                input,
            );
            let mem_h = hits.register(
                "set_asst_card_mem",
                mem_r,
                CursorKind::Pointer,
                Some("Klik untuk buka / tutup daftar Memori".to_string()),
                input,
            );
            if soul_h.clicked {
                state.assistant_card = if state.assistant_card == Some(AssistantCard::Soul) {
                    None
                } else {
                    Some(AssistantCard::Soul)
                };
                state.mem_editing_id = None;
                state.model_dropdown_open = false;
            }
            if mem_h.clicked {
                if state.assistant_card == Some(AssistantCard::Memory) {
                    state.assistant_card = None;
                    state.mem_editing_id = None;
                } else {
                    state.assistant_card = Some(AssistantCard::Memory);
                    state.mem_items = memory::load(store);
                }
                state.model_dropdown_open = false;
            }

            let mem_date = state
                .mem_items
                .first()
                .and_then(|m| {
                    let secs = m.at / 1000;
                    chrono::DateTime::<chrono::Utc>::from_timestamp(secs, 0)
                        .map(|dt| dt.with_timezone(&Local).format("%m.%d.%y").to_string())
                })
                .unwrap_or_else(|| Local::now().format("%m.%d.%y").to_string());

            draw_assistant_gradient_card(
                d2d,
                "asst_grad_soul",
                soul_r,
                true,
                "SOUL",
                "ACCESS WITH CARE",
                &state.soul_date_str,
                None,
                state.assistant_card == Some(AssistantCard::Soul),
                soul_h.hovered,
            );
            let mem_badge = if state.mem_items.is_empty() {
                None
            } else {
                Some(format!("{}", state.mem_items.len()))
            };
            draw_assistant_gradient_card(
                d2d,
                "asst_grad_mem",
                mem_r,
                false,
                "MEMORY",
                "ACCESS WITH CARE",
                &mem_date,
                mem_badge.as_deref(),
                state.assistant_card == Some(AssistantCard::Memory),
                mem_h.hovered,
            );
            y += card_h + 14.0;

            // 2. Expanded Editor Panel ONLY when user clicks SOUL or MEMORY (with liquid unfold)
            if state.assistant_card != state.last_assistant_card {
                state.last_assistant_card = state.assistant_card;
                state.asst_panel_anim = 0.0;
            }
            if state.asst_panel_anim < 1.0 {
                let k = (1.0 - (-15.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
                state.asst_panel_anim += (1.0 - state.asst_panel_anim) * k;
                if (1.0 - state.asst_panel_anim) < 0.004 {
                    state.asst_panel_anim = 1.0;
                }
            }
            let asst_ease = 1.0 - (1.0 - state.asst_panel_anim.clamp(0.0, 1.0)).powi(3);
            if state.assistant_card.is_some() {
                y += (1.0 - asst_ease) * 10.0;
            }
            let rx = inner.x + 12.0;
            let rw = w - 24.0;
            match state.assistant_card {
                Some(AssistantCard::Soul) => {
                    let soul_path = store.soul_md_path();
                    let soul_has_content = !state.soul_inp.text.trim().is_empty()
                        || std::fs::metadata(&soul_path)
                            .map(|m| m.len() > 0)
                            .unwrap_or(false);
                    let msg_h = if state.soul_msg.is_empty() { 0.0 } else { 18.0 };
                    let p_top = y;
                    let p_h = 172.0 + msg_h;
                    draw_card_box(d2d, Rect::new(inner.x, p_top, w, p_h));
                    y += 10.0;

                    let right_btns_w = if soul_has_content { 126.0 } else { 96.0 };
                    d2d.draw_text(
                        "SOUL.md · Kepribadian & Aturan AI",
                        Rect::new(rx, y + 1.0, (rw - right_btns_w - 8.0).max(80.0), 16.0),
                        &TextStyle::default().size(12.0).semibold().color(Color::white(0.92)).vcenter().ellipsis(),
                    );
                    d2d.draw_text(
                        "Tulis gaya bahasa atau instruksi pribadi asisten.",
                        Rect::new(rx, y + 17.0, (rw - right_btns_w - 8.0).max(80.0), 14.0),
                        &TextStyle::default().size(10.0).color(Color::white(0.46)).ellipsis(),
                    );

                    // Top-right controls: [Refresh (only if file/text non-empty)] [FileOutput Circle] [Simpan]
                    let save_r = Rect::new(rx + rw - 66.0, y + 2.0, 66.0, 24.0);
                    let open_r = Rect::new(save_r.x - 30.0, y + 2.0, 24.0, 24.0);
                    if soul_has_content {
                        let ref_r = Rect::new(open_r.x - 28.0, y + 2.0, 24.0, 24.0);
                        d2d.fill_circle(ref_r.center_x(), ref_r.center_y(), 11.5, Color::white(0.065));
                        if draw_icon_btn(
                            d2d,
                            hits,
                            "set_soul_reload",
                            ref_r,
                            IconId::Refresh,
                            12.0,
                            Color::white(0.74),
                            Color::white(0.15),
                            Some("Muat ulang isi SOUL.md"),
                            input,
                        ) {
                            let fresh = store.read_soul_md();
                            state.soul_inp.set_text(&fresh);
                            state.soul_date_str = format_mm_dd_yy_from_meta(&soul_path);
                            state.soul_msg = "SOUL.md dimuat ulang.".to_string();
                        }
                    }

                    d2d.fill_circle(open_r.center_x(), open_r.center_y(), 11.5, Color::white(0.065));
                    if draw_icon_btn(
                        d2d,
                        hits,
                        "set_soul_open",
                        open_r,
                        IconId::FileOutput,
                        12.5,
                        Color::white(0.76),
                        Color::white(0.15),
                        Some("Buka file SOUL.md"),
                        input,
                    ) {
                        if !soul_path.exists() {
                            let _ = store.write_soul_md(&state.soul_inp.text);
                        }
                        system::open_path_async(&soul_path.to_string_lossy());
                    }

                    let save_clicked = draw_primary_btn(
                        d2d,
                        hits,
                        "set_soul_save",
                        save_r,
                        "Simpan",
                        input,
                    );

                    y += 35.0;
                    state.soul_inp.multiline = true;
                    state.soul_inp.top_align = true;
                    state.soul_inp.enter_inserts_newline = true;
                    let soul_st = TextStyle::default()
                        .size(11.0)
                        .color(Color::white(0.92))
                        .line_height(15.5);
                    let soul_act = state.soul_inp.draw(
                        d2d,
                        hits,
                        "set_soul_md",
                        Rect::new(rx, y, rw, 114.0),
                        "Contoh: Selalu jawab ringkas, santai, pakai Bahasa Indonesia.",
                        false,
                        Some(soul_st),
                        input,
                    );
                    if save_clicked || soul_act.submitted {
                        match store.write_soul_md(&state.soul_inp.text) {
                            Ok(p) => {
                                state.soul_date_str = format_mm_dd_yy_from_meta(&p);
                                state.soul_msg = "SOUL.md tersimpan ✓".to_string();
                            }
                            Err(e) => state.soul_msg = e,
                        }
                    }
                    y += 120.0;
                    if !state.soul_msg.is_empty() {
                        d2d.draw_text(
                            &state.soul_msg,
                            Rect::new(rx, y, rw, 16.0),
                            &TextStyle::default().size(10.2).color(Color::rgb(134, 211, 174)).ellipsis(),
                        );
                    }
                    y = p_top + p_h + 14.0;
                }
                Some(AssistantCard::Memory) => {
                    const MEM_CATS: [(&str, &str, Color); 4] = [
                        ("umum", "Umum", Color::rgb(59, 130, 246)),
                        ("profil", "Profil", Color::rgb(168, 85, 247)),
                        ("preferensi", "Preferensi", Color::rgb(236, 72, 153)),
                        ("proyek", "Proyek", Color::rgb(245, 158, 11)),
                    ];
                    let cat_color = |raw: &str| -> (&str, Color) {
                        for &(k, lbl, col) in &MEM_CATS {
                            if raw.trim().eq_ignore_ascii_case(k) {
                                return (lbl, col);
                            }
                        }
                        ("Umum", Color::rgb(59, 130, 246))
                    };

                    state.mem_fact_inp.multiline = true;
                    state.mem_fact_inp.top_align = true;
                    state.mem_fact_inp.enter_inserts_newline = false;
                    let mem_inp_st = TextStyle::default()
                        .size(11.0)
                        .color(Color::white(0.92))
                        .line_height(15.5);
                    let mem_inp_h = state.mem_fact_inp.measure_composer_height(
                        d2d,
                        rw,
                        10.0,
                        10.0,
                        &mem_inp_st,
                        34.0,
                        108.0,
                    );

                    let shown_items: Vec<AiMemoryEntry> =
                        state.mem_items.iter().take(8).cloned().collect();
                    let subbar_h = if shown_items.is_empty() { 0.0 } else { 24.0 };
                    let list_h = if shown_items.is_empty() {
                        30.0
                    } else {
                        shown_items.len() as f32 * 31.0
                    };
                    let msg_h = if state.mem_msg.is_empty() { 0.0 } else { 18.0 };
                    let p_top = y;
                    let p_h = 46.0 + mem_inp_h + 8.0 + subbar_h + list_h + msg_h + 10.0;
                    draw_card_box(d2d, Rect::new(inner.x, p_top, w, p_h));
                    y += 10.0;

                    let is_edit_mode = state.mem_editing_id.is_some();
                    let cur_cat_idx = state.mem_cat_idx % MEM_CATS.len();
                    let cur_cat = MEM_CATS[cur_cat_idx].0;

                    let title_x = rx;
                    d2d.draw_text(
                        "MEMORY",
                        Rect::new(title_x, y + 2.0, 74.0, 20.0),
                        &TextStyle::default().size(12.5).semibold().color(Color::white(0.94)).vcenter(),
                    );
                    if is_edit_mode {
                        let badge_r = Rect::new(title_x + 70.0, y + 3.0, 62.0, 18.0);
                        d2d.fill_rounded_rect(badge_r, 9.0, Color::rgba(59, 130, 246, 0.22));
                        d2d.draw_text(
                            "Edit ×",
                            badge_r,
                            &TextStyle::default()
                                .size(9.5)
                                .semibold()
                                .color(Color::rgb(147, 197, 253))
                                .center()
                                .vcenter(),
                        );
                        let eh = hits.register(
                            "set_mem_cancel_edit",
                            badge_r,
                            CursorKind::Pointer,
                            Some("Batal edit memori".to_string()),
                            input,
                        );
                        if eh.clicked {
                            state.mem_editing_id = None;
                            state.mem_fact_inp.clear();
                        }
                    }

                    // Top-right: Colored category dots (expand to pill on click/hover) + [Simpan] button
                    let save_lbl = if is_edit_mode { "Update" } else { "Simpan" };
                    let save_r = Rect::new(rx + rw - 66.0, y, 66.0, 24.0);
                    let add_mem_clicked = draw_primary_btn(
                        d2d,
                        hits,
                        "set_mem_add",
                        save_r,
                        save_lbl,
                        input,
                    );

                    // Lay out colored grouping dots right-to-left beside Simpan (static width, no hover expand)
                    let mut chip_widths = [18.0f32; 4];
                    for (ci, (_, clbl, _)) in MEM_CATS.iter().enumerate() {
                        if ci == cur_cat_idx {
                            let (tw, _) = d2d.measure_text(
                                clbl,
                                90.0,
                                &TextStyle::default().size(9.5).semibold(),
                            );
                            chip_widths[ci] = (tw + 20.0).max(46.0);
                        }
                    }
                    let mut cx_right = save_r.x - 8.0;
                    let mut chip_rects = [Rect::default(); 4];
                    for ci in (0..MEM_CATS.len()).rev() {
                        let cw = chip_widths[ci];
                        cx_right -= cw;
                        chip_rects[ci] = Rect::new(cx_right, y + 1.0, cw, 22.0);
                        cx_right -= 4.0;
                    }
                    for (ci, (_, clbl, ccol)) in MEM_CATS.iter().enumerate() {
                        let cr = chip_rects[ci];
                        let ch = hits.register(
                            format!("set_mem_cat_{}", ci),
                            cr,
                            CursorKind::Pointer,
                            Some(format!("Kategori: {}", clbl)),
                            input,
                        );
                        let active = ci == cur_cat_idx;
                        if active {
                            d2d.fill_rounded_rect(cr, 11.0, ccol.with_alpha(0.22));
                            d2d.stroke_rounded_rect(cr, 11.0, 1.0, ccol.with_alpha(0.65));
                            d2d.fill_circle(cr.x + 9.0, cr.center_y(), 3.2, *ccol);
                            d2d.draw_text(
                                clbl,
                                Rect::new(cr.x + 15.0, cr.y, (cr.w - 19.0).max(16.0), cr.h),
                                &TextStyle::default()
                                    .size(9.5)
                                    .semibold()
                                    .color(ccol.lerp(Color::white(1.0), 0.55))
                                    .vcenter(),
                            );
                        } else {
                            if ch.hovered {
                                d2d.stroke_circle(cr.center_x(), cr.center_y(), 6.2, 1.1, ccol.with_alpha(0.58));
                            }
                            d2d.fill_circle(
                                cr.center_x(),
                                cr.center_y(),
                                4.2,
                                ccol.with_alpha(if ch.hovered { 1.0 } else { 0.85 }),
                            );
                        }
                        if ch.clicked {
                            state.mem_cat_idx = ci;
                        }
                    }

                    y += 32.0;

                    // Expanding multiline Memory input (Shift+Enter grows box, Enter saves)
                    let mem_act = state.mem_fact_inp.draw(
                        d2d,
                        hits,
                        "set_mem_inp",
                        Rect::new(rx, y, rw, mem_inp_h),
                        "Tambah fakta... (Enter simpan, Shift+Enter baris baru)",
                        false,
                        Some(mem_inp_st),
                        input,
                    );
                    if add_mem_clicked || mem_act.submitted {
                        let fact = state.mem_fact_inp.text.trim().to_string();
                        if !fact.is_empty() {
                            if let Some(edit_id) = state.mem_editing_id.take() {
                                let upd = memory::update(store, Some(ui), &edit_id, &fact, cur_cat);
                                state.mem_msg = if upd.is_some() {
                                    "Memori diperbarui ✓".to_string()
                                } else {
                                    "Gagal memperbarui memori.".to_string()
                                };
                            } else {
                                let saved = memory::save(store, Some(ui), &fact, cur_cat);
                                state.mem_msg = if saved.is_some() {
                                    "Memori tersimpan ✓".to_string()
                                } else {
                                    "Gagal menyimpan memori.".to_string()
                                };
                            }
                            state.mem_fact_inp.clear();
                            state.mem_items = memory::load(store);
                        }
                    }
                    y += mem_inp_h + 8.0;

                    if shown_items.is_empty() {
                        d2d.draw_text(
                            "Belum ada memori tersimpan. Tulis fakta di atas atau lewat chat AI.",
                            Rect::new(rx, y, rw, 24.0),
                            &TextStyle::default().size(10.5).color(Color::white(0.42)).vcenter().ellipsis(),
                        );
                        y += 30.0;
                    } else {
                        // Compact count + minimalist Trash all icon button
                        d2d.draw_text(
                            &format!("{} tersimpan", state.mem_items.len()),
                            Rect::new(rx + 2.0, y, rw - 32.0, 18.0),
                            &TextStyle::default().size(9.8).color(Color::white(0.44)).vcenter(),
                        );
                        let clr_r = Rect::new(rx + rw - 22.0, y - 1.0, 20.0, 20.0);
                        d2d.fill_circle(clr_r.center_x(), clr_r.center_y(), 9.5, Color::white(0.05));
                        if draw_icon_btn(
                            d2d,
                            hits,
                            "set_mem_clear",
                            clr_r,
                            IconId::Trash,
                            11.0,
                            Color::white(0.54),
                            Color::rgba(239, 68, 68, 0.24),
                            Some("Hapus semua memori"),
                            input,
                        ) {
                            memory::clear(store, Some(ui));
                            state.mem_items.clear();
                            state.mem_editing_id = None;
                            state.mem_fact_inp.clear();
                            state.mem_msg = "Semua memori dibersihkan.".to_string();
                        }
                        y += subbar_h;

                        for (mi, item) in shown_items.iter().enumerate() {
                            let row_r = Rect::new(rx, y, rw, 27.0);
                            let is_editing =
                                state.mem_editing_id.as_deref() == Some(item.id.as_str());
                            let row_hov = row_r.contains(input.mouse_x, input.mouse_y);
                            let (cat_lbl, cat_col) = cat_color(&item.category);
                            d2d.fill_rounded_rect(
                                row_r,
                                8.0,
                                if is_editing {
                                    cat_col.with_alpha(0.12)
                                } else if row_hov {
                                    Color::white(0.065)
                                } else {
                                    Color::white(0.032)
                                },
                            );
                            if is_editing {
                                d2d.stroke_rounded_rect(row_r, 8.0, 1.0, cat_col.with_alpha(0.45));
                            }

                            let text_x = if row_hov || is_editing {
                                let (cw_lbl, _) = d2d.measure_text(
                                    cat_lbl,
                                    80.0,
                                    &TextStyle::default().size(9.0).semibold(),
                                );
                                let pill_w = (cw_lbl + 14.0).clamp(44.0, 74.0);
                                let cat_pill = Rect::new(row_r.x + 6.0, row_r.center_y() - 8.5, pill_w, 17.0);
                                d2d.fill_rounded_rect(cat_pill, 8.5, cat_col.with_alpha(0.18));
                                d2d.stroke_rounded_rect(cat_pill, 8.5, 1.0, cat_col.with_alpha(0.44));
                                d2d.draw_text(
                                    cat_lbl,
                                    cat_pill,
                                    &TextStyle::default()
                                        .size(9.0)
                                        .semibold()
                                        .color(cat_col.lerp(Color::white(1.0), 0.55))
                                        .center()
                                        .vcenter()
                                        .ellipsis(),
                                );
                                cat_pill.right() + 8.0
                            } else {
                                d2d.fill_circle(row_r.x + 12.0, row_r.center_y(), 3.6, cat_col);
                                row_r.x + 23.0
                            };

                            let action_reserve = if row_hov || is_editing { 46.0 } else { 10.0 };
                            let single_line_fact = item.fact.replace('\n', " · ");
                            d2d.draw_text(
                                &single_line_fact,
                                Rect::new(
                                    text_x,
                                    row_r.y,
                                    (row_r.right() - action_reserve - text_x).max(40.0),
                                    row_r.h,
                                ),
                                &TextStyle::default()
                                    .size(10.8)
                                    .color(Color::white(0.88))
                                    .vcenter()
                                    .ellipsis(),
                            );

                            if row_hov || is_editing {
                                let edit_r = Rect::new(row_r.right() - 44.0, row_r.center_y() - 9.0, 18.0, 18.0);
                                if draw_icon_btn(
                                    d2d,
                                    hits,
                                    &format!("set_mem_edit_{}", mi),
                                    edit_r,
                                    IconId::Edit,
                                    11.0,
                                    if is_editing {
                                        cat_col.lerp(Color::white(1.0), 0.45)
                                    } else {
                                        Color::white(0.60)
                                    },
                                    cat_col.with_alpha(0.22),
                                    Some("Edit memori ini"),
                                    input,
                                ) {
                                    state.mem_editing_id = Some(item.id.clone());
                                    state.mem_fact_inp.set_text(&item.fact);
                                    if let Some(ci) = MEM_CATS
                                        .iter()
                                        .position(|&(k, _, _)| k.eq_ignore_ascii_case(&item.category))
                                    {
                                        state.mem_cat_idx = ci;
                                    }
                                    hits.focused_input = Some("input:set_mem_inp".to_string());
                                }

                                let del_r = Rect::new(row_r.right() - 22.0, row_r.center_y() - 9.0, 18.0, 18.0);
                                let dh = hits.register(
                                    format!("set_mem_del_{}", mi),
                                    del_r,
                                    CursorKind::Pointer,
                                    Some("Hapus memori ini".to_string()),
                                    input,
                                );
                                if dh.hovered {
                                    d2d.fill_circle(del_r.center_x(), del_r.center_y(), 8.5, Color::rgba(239, 68, 68, 0.22));
                                }
                                d2d.draw_text(
                                    "×",
                                    del_r,
                                    &TextStyle::default()
                                        .size(12.5)
                                        .color(if dh.hovered { Color::rgb(248, 113, 113) } else { Color::white(0.45) })
                                        .center()
                                        .vcenter(),
                                );
                                if dh.clicked {
                                    if state.mem_editing_id.as_deref() == Some(item.id.as_str()) {
                                        state.mem_editing_id = None;
                                        state.mem_fact_inp.clear();
                                    }
                                    let removed = memory::delete(store, Some(ui), &item.id);
                                    state.mem_items = memory::load(store);
                                    state.mem_msg = if removed > 0 {
                                        "Memori dihapus.".to_string()
                                    } else {
                                        String::new()
                                    };
                                }
                            }
                            y += 31.0;
                        }
                    }
                    if !state.mem_msg.is_empty() {
                        d2d.draw_text(
                            &state.mem_msg,
                            Rect::new(rx, y + 2.0, rw, 16.0),
                            &TextStyle::default().size(10.0).color(Color::rgb(134, 211, 174)).ellipsis(),
                        );
                    }
                    y = p_top + p_h + 14.0;
                }
                None => {}
            }

            // 3. Redesigned User-Friendly AI API Key & Model Card
            y = group_label(d2d, inner.x, y, w, "Otak AI (API Key & Model)");

            // Build model list options for active provider tab
            let cur_tab = state.ai_provider_tab;
            let dd_options: Vec<(String, String)> = match cur_tab {
                0 => {
                    let mut opts: Vec<(String, String)> = vec![(
                        router::GEMINI_AUTO_MODEL.to_string(),
                        "Auto · Routing Otomatis (Disarankan)".to_string(),
                    )];
                    let curated_tag = |id: &str| -> Option<&'static str> {
                        router::GEMINI_CURATED_MODELS
                            .iter()
                            .find(|(cid, _)| cid.eq_ignore_ascii_case(id))
                            .map(|(_, tag)| *tag)
                    };
                    if !state.gemini_models.is_empty() {
                        for m in &state.gemini_models {
                            let clean = router::normalize_model_id(AiProviderKind::Gemini, m);
                            if !clean.is_empty()
                                && !opts.iter().any(|(x, _)| x.eq_ignore_ascii_case(&clean))
                            {
                                let tag = curated_tag(&clean).unwrap_or("Live API").to_string();
                                opts.push((clean, tag));
                            }
                        }
                    }
                    for &(id, tag) in router::GEMINI_CURATED_MODELS {
                        if !opts.iter().any(|(x, _)| x.eq_ignore_ascii_case(id)) {
                            opts.push((id.to_string(), tag.to_string()));
                        }
                    }
                    opts
                }
                1 => {
                    let mut opts: Vec<(String, String)> = [
                        ("gpt-4o-mini", "OpenAI · Cepat"),
                        ("gpt-4o", "OpenAI · Pintar"),
                        ("llama-3.3-70b-versatile", "Groq · Gratis/Cepat"),
                        ("openai/gpt-4o-mini", "OpenRouter"),
                    ]
                    .iter()
                    .map(|(id, tag)| ((*id).to_string(), (*tag).to_string()))
                    .collect();
                    for m in &state.openai_models {
                        if !opts.iter().any(|(x, _)| x == m) {
                            opts.push((m.clone(), "Live API".to_string()));
                        }
                    }
                    opts
                }
                _ => {
                    let mut opts: Vec<(String, String)> = state
                        .router_models
                        .iter()
                        .map(|m| (m.clone(), "Router".to_string()))
                        .collect();
                    if opts.is_empty() {
                        opts.push(("gemini-2.5-flash".to_string(), "Default".to_string()));
                        opts.push(("qwen2.5:7b".to_string(), "Ollama".to_string()));
                    }
                    opts
                }
            };
            let model_dd_open = state.model_dropdown_open && !state.model_custom_mode;
            let dd_shown_count = dd_options.len().min(9);
            let dd_panel_h = if model_dd_open {
                12.0 + (dd_shown_count as f32) * 28.0
            } else {
                0.0
            };

            let provider_body_h = match cur_tab {
                0 => 142.0, // Gemini: 1. Key + Create Link, 2. Model Dropdown
                1 => 176.0, // OpenAI/Groq: Presets + URL + Key + Model Dropdown
                _ => 142.0, // Router: URL + Key + Model Dropdown
            };
            let msg_extra = if state.router_msg.is_empty() { 0.0 } else { 22.0 };
            let card_top = y;
            let card_h = 84.0 + provider_body_h + dd_panel_h + 78.0 + msg_extra;
            draw_card_box(d2d, Rect::new(inner.x, card_top, w, card_h));
            y += 10.0;

            // Active Routing Priority row FIRST (above provider tabs)
            let prio_seg_w = 248.0_f32.min((rw * 0.66).max(160.0));
            let prio_lbl_w = (rw - prio_seg_w - 8.0).max(60.0);
            d2d.draw_text(
                "Prioritas Utama",
                Rect::new(rx, y, prio_lbl_w, 26.0),
                &TextStyle::default().size(11.0).medium().color(Color::white(0.76)).vcenter(),
            );
            if let Some(prio) = draw_segmented(
                d2d,
                hits,
                "set_ai_prio",
                Rect::new(rx + rw - prio_seg_w, y, prio_seg_w, 24.0),
                &[
                    ("auto", "Auto"),
                    ("gemini", "Gemini"),
                    ("openai", "OpenAI"),
                    ("router", "Router"),
                ],
                &settings.dn_ai_primary_provider,
                None,
                input,
            ) {
                patch_str(store, ui, "dnAiPrimaryProvider", &prio);
            }
            y += 32.0;

            // Provider Switcher Tabs — quiet monochrome surface with authentic brand marks
            let p_tabs: [(usize, IconId, &str); 3] = [
                (0, IconId::LogoGemini, "Gemini API"),
                (1, IconId::LogoOpenAi, "OpenAI / Groq"),
                (2, IconId::Globe, "Local Router"),
            ];
            let pt_gap = 8.0;
            let pt_w = ((rw - pt_gap * 2.0) / 3.0).max(80.0);
            for (idx, p_icon, p_lbl) in p_tabs {
                let tr_r = Rect::new(rx + idx as f32 * (pt_w + pt_gap), y, pt_w, 30.0);
                let act = state.ai_provider_tab == idx;
                let th = hits.register(
                    format!("set_ai_ptab_{}", idx),
                    tr_r,
                    CursorKind::Pointer,
                    None,
                    input,
                );
                d2d.fill_rounded_rect(
                    tr_r,
                    9.0,
                    if act {
                        Color::white(0.11)
                    } else if th.hovered {
                        Color::white(0.06)
                    } else {
                        Color::white(0.025)
                    },
                );
                d2d.stroke_rounded_rect(
                    tr_r,
                    9.0,
                    1.0,
                    if act {
                        Color::white(0.24)
                    } else {
                        Color::white(0.07)
                    },
                );
                d2d.draw_icon(
                    p_icon,
                    Rect::new(tr_r.x + 10.0, tr_r.center_y() - 6.5, 13.0, 13.0),
                    Color::white(if act { 0.94 } else { 0.56 }),
                    1.8,
                    1.0,
                );
                d2d.draw_text(
                    p_lbl,
                    Rect::new(tr_r.x + 28.0, tr_r.y, tr_r.w - 34.0, tr_r.h),
                    &TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::white(if act { 0.96 } else { 0.60 }))
                        .vcenter()
                        .ellipsis(),
                );
                if th.clicked && state.ai_provider_tab != idx {
                    state.ai_provider_tab = idx;
                    state.model_dropdown_open = false;
                    state.model_custom_mode = false;
                }
            }
            y += 40.0;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            y += 10.0;

            // Provider-Specific Form + Model Dropdown
            if cur_tab == 0 {
                // Step 1: Gemini API Key + quick get key link
                d2d.draw_text(
                    "1. Tempel Gemini API Key",
                    Rect::new(rx, y, rw - 118.0, 18.0),
                    &TextStyle::default().size(11.2).medium().color(Color::white(0.90)).vcenter(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_g_getkey",
                    Rect::new(rx + rw - 110.0, y - 2.0, 110.0, 20.0),
                    "Buat API Key ↗",
                    false,
                    None,
                    input,
                ) {
                    system::open_url_async("https://aistudio.google.com/apikey");
                }
                y += 22.0;
                state.gemini_key_inp.draw(
                    d2d,
                    hits,
                    "set_g_key",
                    Rect::new(rx, y, rw, 26.0),
                    "Tempel key Google AI Studio di sini (AIzaSy...)",
                    true,
                    None,
                    input,
                );
                y += 34.0;

                // Step 2: Gemini Model Dropdown + editable field
                d2d.draw_text(
                    "2. Pilih Model Gemini",
                    Rect::new(rx, y, rw, 18.0),
                    &TextStyle::default().size(11.2).medium().color(Color::white(0.90)).vcenter(),
                );
                y += 22.0;
            } else if cur_tab == 1 {
                // Quick Presets row
                d2d.draw_text(
                    "Preset cepat:",
                    Rect::new(rx, y, 78.0, 22.0),
                    &TextStyle::default().size(10.5).color(Color::white(0.55)).vcenter(),
                );
                let mut px = rx + 80.0;
                for (pid, plbl, purl, pmod) in [
                    ("oa", "OpenAI", "https://api.openai.com/v1", "gpt-4o-mini"),
                    ("gq", "Groq", "https://api.groq.com/openai/v1", "llama-3.3-70b-versatile"),
                    ("or", "OpenRouter", "https://openrouter.ai/api/v1", "openai/gpt-4o-mini"),
                ] {
                    if draw_pill_btn(
                        d2d,
                        hits,
                        &format!("set_oa_pre_{}", pid),
                        Rect::new(px, y, 76.0, 22.0),
                        plbl,
                        state.openai_url_inp.text.trim() == purl,
                        None,
                        input,
                    ) {
                        state.openai_url_inp.set_text(purl);
                        state.openai_model_inp.set_text(pmod);
                    }
                    px += 82.0;
                }
                y += 28.0;
                d2d.draw_text("Endpoint URL", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(Color::white(0.72)).vcenter());
                state.openai_url_inp.draw(d2d, hits, "set_oa_url", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "https://api.openai.com/v1", false, None, input);
                y += 30.0;
                d2d.draw_text("API Key", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(Color::white(0.72)).vcenter());
                state.openai_key_inp.draw(d2d, hits, "set_oa_key", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "sk-... / gsk_...", true, None, input);
                y += 32.0;
                d2d.draw_text("Model", Rect::new(rx, y, rw, 18.0), &TextStyle::default().size(11.0).medium().color(Color::white(0.84)).vcenter());
                y += 22.0;
            } else {
                d2d.draw_text("Router URL", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(Color::white(0.72)).vcenter());
                state.router_url_inp.draw(d2d, hits, "set_r_url", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "http://127.0.0.1:11434/v1", false, None, input);
                y += 30.0;
                d2d.draw_text("API Key", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(Color::white(0.72)).vcenter());
                state.router_key_inp.draw(d2d, hits, "set_r_key", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "Opsional untuk localhost", true, None, input);
                y += 32.0;
                d2d.draw_text("Default Model", Rect::new(rx, y, rw, 18.0), &TextStyle::default().size(11.0).medium().color(Color::white(0.84)).vcenter());
                y += 22.0;
            }

            // Single Clean Unified Model Selector (no duplicate side-by-side input!)
            let cur_model_txt = match cur_tab {
                0 => router::normalize_model_id(AiProviderKind::Gemini, &state.gemini_model_inp.text),
                1 => state.openai_model_inp.text.trim().to_string(),
                _ => state.router_model_inp.text.trim().to_string(),
            };
            let toggle_w = 72.0;
            let main_w = (rw - toggle_w - 8.0).max(160.0);
            let main_r = Rect::new(rx, y, main_w, 27.0);
            if !state.model_custom_mode {
                let dd_h = hits.register(
                    "set_ai_mod_dd_toggle",
                    main_r,
                    CursorKind::Pointer,
                    None,
                    input,
                );
                d2d.fill_rounded_rect(
                    main_r,
                    8.0,
                    Color::white(if dd_h.hovered || state.model_dropdown_open { 0.11 } else { 0.06 }),
                );
                d2d.stroke_rounded_rect(
                    main_r,
                    8.0,
                    1.0,
                    Color::white(if state.model_dropdown_open { 0.28 } else { 0.11 }),
                );
                let dd_label = if cur_tab == 0 && router::is_gemini_auto_model(&cur_model_txt) {
                    if let Some(active) = router::last_gemini_routed_model() {
                        format!("auto · {}", active)
                    } else {
                        "auto · Routing Otomatis".to_string()
                    }
                } else if cur_model_txt.is_empty() {
                    "Pilih model...".to_string()
                } else {
                    cur_model_txt.clone()
                };
                d2d.draw_text(
                    &dd_label,
                    Rect::new(main_r.x + 10.0, main_r.y, main_r.w - 30.0, main_r.h),
                    &TextStyle::default().size(11.0).medium().color(Color::white(0.92)).vcenter().ellipsis(),
                );
                d2d.draw_icon(
                    IconId::ChevronDown,
                    Rect::new(main_r.right() - 19.0, main_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.68),
                    1.8,
                    1.0,
                );
                if dd_h.clicked {
                    state.model_dropdown_open = !state.model_dropdown_open;
                }
            } else {
                match cur_tab {
                    0 => {
                        state.gemini_model_inp.draw(d2d, hits, "set_g_mod", main_r, "Ketik ID model Gemini...", false, None, input);
                    }
                    1 => {
                        state.openai_model_inp.draw(d2d, hits, "set_oa_mod", main_r, "Ketik ID model OpenAI/Groq...", false, None, input);
                    }
                    _ => {
                        state.router_model_inp.draw(d2d, hits, "set_r_mod", main_r, "Ketik ID model Router...", false, None, input);
                    }
                }
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_ai_mod_custom_toggle",
                Rect::new(main_r.right() + 8.0, y + 1.0, toggle_w, 25.0),
                if state.model_custom_mode { "Daftar" } else { "Custom" },
                state.model_custom_mode,
                None,
                input,
            ) {
                state.model_custom_mode = !state.model_custom_mode;
                if state.model_custom_mode {
                    state.model_dropdown_open = false;
                }
            }
            y += 33.0;

            if model_dd_open {
                let panel = Rect::new(rx, y, rw, dd_panel_h - 4.0);
                d2d.fill_rounded_rect(panel, 10.0, Color::rgba(16, 18, 24, 0.98));
                d2d.stroke_rounded_rect(panel, 10.0, 1.0, Color::white(0.12));
                for (mi, (m_id, m_tag)) in dd_options.iter().take(dd_shown_count).enumerate() {
                    let opt_r = Rect::new(panel.x + 5.0, panel.y + 4.0 + mi as f32 * 28.0, panel.w - 10.0, 26.0);
                    let is_sel = if cur_tab == 0 && m_id.eq_ignore_ascii_case(router::GEMINI_AUTO_MODEL) {
                        router::is_gemini_auto_model(&cur_model_txt)
                    } else {
                        cur_model_txt.eq_ignore_ascii_case(m_id)
                    };
                    let oh = hits.register(
                        format!("set_ai_mod_opt_{}", mi),
                        opt_r,
                        CursorKind::Pointer,
                        None,
                        input,
                    );
                    if is_sel {
                        d2d.fill_rounded_rect(opt_r, 7.0, Color::white(0.10));
                    } else if oh.hovered {
                        d2d.fill_rounded_rect(opt_r, 7.0, Color::white(0.055));
                    }
                    if is_sel {
                        d2d.draw_icon(
                            IconId::Check,
                            Rect::new(opt_r.x + 7.0, opt_r.center_y() - 5.5, 11.0, 11.0),
                            Color::white(0.92),
                            2.0,
                            1.0,
                        );
                    }
                    d2d.draw_text(
                        m_id,
                        Rect::new(opt_r.x + 24.0, opt_r.y, (opt_r.w - 150.0).max(80.0), opt_r.h),
                        &TextStyle::default()
                            .size(11.0)
                            .medium()
                            .color(Color::white(if is_sel { 0.98 } else { 0.80 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    d2d.draw_text(
                        m_tag,
                        Rect::new(opt_r.right() - 124.0, opt_r.y, 118.0, opt_r.h),
                        &TextStyle::default()
                            .size(9.5)
                            .color(Color::white(0.48))
                            .right()
                            .vcenter()
                            .ellipsis(),
                    );
                    if oh.clicked {
                        match cur_tab {
                            0 => {
                                state.gemini_model_inp.set_text(m_id);
                                patch_str(store, ui, "dnGeminiModel", m_id);
                            }
                            1 => {
                                state.openai_model_inp.set_text(m_id);
                                patch_str(store, ui, "dnOpenaiModel", m_id);
                            }
                            _ => {
                                state.router_model_inp.set_text(m_id);
                                patch_str(store, ui, "dnRouterModel", m_id);
                            }
                        }
                        state.model_dropdown_open = false;
                    }
                }
                y += dd_panel_h;
            }

            y += 6.0;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            y += 10.0;

            // Action row: Save & Test directly persists edits FIRST before testing!
            let test_lbl = if state.ai_testing {
                "Menghubungkan..."
            } else {
                match cur_tab {
                    0 => "Simpan & Tes Gemini",
                    1 => "Simpan & Tes OpenAI",
                    _ => "Simpan & Tes Router",
                }
            };
            if draw_primary_btn(
                d2d,
                hits,
                "set_ai_save_test",
                Rect::new(rx, y, 154.0, 26.0),
                test_lbl,
                input,
            ) && !state.ai_testing
            {
                let clean_gm = router::normalize_model_id(AiProviderKind::Gemini, &state.gemini_model_inp.text);
                let final_gm = if clean_gm.is_empty() {
                    router::GEMINI_AUTO_MODEL.to_string()
                } else {
                    clean_gm
                };
                state.gemini_model_inp.set_text(&final_gm);

                let mut m = Map::new();
                m.insert("dnRouterBaseUrl".to_string(), Value::String(state.router_url_inp.text.trim().to_string()));
                m.insert("dnRouterModel".to_string(), Value::String(state.router_model_inp.text.trim().to_string()));
                m.insert("dnGeminiModel".to_string(), Value::String(final_gm));
                m.insert("dnOpenaiBaseUrl".to_string(), Value::String(state.openai_url_inp.text.trim().to_string()));
                m.insert("dnOpenaiModel".to_string(), Value::String(state.openai_model_inp.text.trim().to_string()));
                store.patch_settings(Some(ui), m);
                let _ = store.write_router_api_key(Some(ui), state.router_key_inp.text.trim());
                let _ = store.write_gemini_api_key(Some(ui), state.gemini_key_inp.text.trim());
                let _ = store.write_openai_api_key(Some(ui), state.openai_key_inp.text.trim());

                let (kind, pname) = match cur_tab {
                    0 => (AiProviderKind::Gemini, "gemini"),
                    1 => (AiProviderKind::OpenAi, "openai"),
                    _ => (AiProviderKind::Router, "router"),
                };
                if cur_tab == 0 && !state.gemini_key_inp.text.trim().is_empty() && settings.dn_ai_primary_provider == "auto" {
                    patch_str(store, ui, "dnAiPrimaryProvider", "gemini");
                }
                state.ai_testing = true;
                state.router_msg = "Menyimpan key & menguji koneksi API...".to_string();
                let st = store.clone();
                let u = ui.clone();
                let p_tag = pname.to_string();
                rt.spawn(async move {
                    let (ok, models, msg) = router::probe_single_provider(&st, Some(&u), kind).await;
                    u.send(UiEvent::RouterModelsResult {
                        provider: p_tag,
                        ok,
                        models,
                        msg,
                    });
                });
            }

            // AI Access (Auto / Manual) right-aligned neatly
            if let Some(mode) = draw_segmented(
                d2d,
                hits,
                "set_ai_access",
                Rect::new(rx + rw - 134.0, y, 134.0, 25.0),
                &[("auto", "Auto"), ("manual", "Manual")],
                &settings.dn_ai_access_mode,
                None,
                input,
            ) {
                patch_str(store, ui, "dnAiAccessMode", &mode);
            }
            d2d.draw_text(
                "Izin Aksi",
                Rect::new(rx + rw - 196.0, y, 56.0, 25.0),
                &TextStyle::default().size(10.2).color(Color::white(0.55)).right().vcenter(),
            );
            y += 32.0;

            if !state.router_msg.is_empty() {
                let is_good = state.router_msg.contains("✓") || state.router_msg.contains("OK");
                d2d.draw_text(
                    &state.router_msg,
                    Rect::new(rx, y, rw, 18.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(if is_good { Color::rgb(134, 211, 174) } else { Color::rgb(226, 184, 114) })
                        .ellipsis(),
                );
            }
            y = card_top + card_h + 14.0;

            // Highlight API Key card if jumped from search / Realtime card
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, card_top, w, card_h),
                12.0,
                state,
                &["ai_api_key", "ai_gemini", "ai_openai", "ai_router", "ai_access_mode"],
                input.now_ms,
            );

            // ── Desktop AI Engine Card ──────────────────────────────────────
            y = group_label(d2d, inner.x, y, w, tr_s("Desktop AI Engine", "Mesin AI Desktop"));
            let engine_top = y;
            let engine_h = 314.0;
            draw_card_box(d2d, Rect::new(inner.x, engine_top, w, engine_h));

            let mode_lbl = tr_s("Control Mode", "Mode Kontrol");
            d2d.draw_text(
                mode_lbl,
                Rect::new(inner.x + 12.0, y + 10.0, 140.0, 24.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter(),
            );
            let pill_w = 148.0;
            let pill_r = Rect::new(inner.x + w - pill_w - 12.0, y + 10.0, pill_w, 24.0);
            let pill_accent = if settings.dive_mode {
                Color::rgb(245, 158, 11)
            } else {
                Color::rgb(56, 189, 248)
            };
            d2d.fill_rounded_rect(pill_r, 12.0, pill_accent.with_alpha(0.14));
            d2d.stroke_rounded_rect(pill_r, 12.0, 1.0, pill_accent.with_alpha(0.36));
            d2d.fill_circle(pill_r.x + 12.0, pill_r.center_y(), 3.2, pill_accent);
            d2d.draw_text(
                if settings.dive_mode {
                    tr_s("Dive (Direct)", "Dive (Langsung)")
                } else {
                    tr_s("Adaptive (Vision)", "Adaptif (Vision)")
                },
                Rect::new(pill_r.x + 20.0, pill_r.y, pill_r.w - 26.0, pill_r.h),
                &TextStyle::default()
                    .size(10.8)
                    .semibold()
                    .color(if settings.dive_mode {
                        Color::rgb(252, 211, 77)
                    } else {
                        Color::rgb(125, 211, 252)
                    })
                    .vcenter()
                    .ellipsis(),
            );
            let mode_sub = if settings.dive_mode {
                tr_s(
                    "Direct cursor-first execution like DeskDive/Freefall — no long output popup, real OS cursor only.",
                    "Eksekusi langsung ala DeskDive/Freefall — tanpa popup panjang, status ringkas di kursor asli.",
                )
            } else {
                tr_s(
                    "Vision-first desktop control with real OS cursor, and Guide annotations when you ask for explanations.",
                    "Kontrol desktop vision-first pakai kursor asli, dan otomatis coret Guide saat kamu minta penjelasan.",
                )
            };
            d2d.draw_text(
                mode_sub,
                Rect::new(inner.x + 12.0, y + 38.0, w - 24.0, 16.0),
                &TextStyle::default()
                    .size(10.0)
                    .color(Color::white(0.56))
                    .vcenter()
                    .ellipsis(),
            );
            y += 60.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_dive_mode",
                Rect::new(inner.x, y, w, 48.0),
                "Dive",
                Some(tr_s(
                    "Direct DeskDive/Freefall mode: instant clicks, no long output, compact status beside real cursor",
                    "Mode langsung ala DeskDive/Freefall: klik cepat tanpa output panjang, status di dekat kursor asli",
                )),
                settings.dive_mode,
                false,
                input,
            ) {
                patch_bool(store, ui, "diveMode", v);
            }
            y += 48.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_screen_stream",
                Rect::new(inner.x, y, w, 48.0),
                tr_s("Automatic Screen Stream", "Stream Layar Otomatis"),
                Some(tr_s(
                    "Keeps a lightweight ring buffer active during Live Voice & tasks",
                    "Ring-buffer layar ringan aktif saat Live Voice & tugas desktop",
                )),
                settings.ai_screen_stream_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiScreenStreamEnabled", v);
            }
            y += 48.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_private_win",
                Rect::new(inner.x, y, w, 48.0),
                tr_s("Private Mode (Mask Other Windows)", "Mode Privat (Masking Window Lain)"),
                Some(tr_s(
                    "Masks pixels outside the active foreground window before sending",
                    "Menyembunyikan area di luar jendela aktif sebelum dikirim ke AI",
                )),
                settings.ai_private_window_mode,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiPrivateWindowMode", v);
            }
            y += 48.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_stream_acts",
                Rect::new(inner.x, y, w, 48.0),
                tr_s("Line-by-Line Action Streaming", "Streaming Aksi Per-Baris"),
                Some(tr_s(
                    "Runs the first command while remaining actions are still streaming",
                    "Menjalankan aksi pertama sementara perintah berikutnya masih streaming",
                )),
                settings.ai_streaming_actions,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiStreamingActions", v);
            }
            y += 48.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            // Fast Decider Model (Optional)
            d2d.draw_text(
                tr_s("Fast Decider Model (Optional)", "Fast Decider Model (Opsional)"),
                Rect::new(inner.x + 12.0, y + 7.0, w - 24.0, 16.0),
                &TextStyle::default()
                    .size(11.0)
                    .medium()
                    .color(Color::white(0.84))
                    .vcenter(),
            );
            let fd_btn_w = 64.0;
            let fd_inp_r = Rect::new(inner.x + 12.0, y + 26.0, (w - 24.0 - fd_btn_w - 8.0).max(120.0), 26.0);
            let fd_act = state.fast_decider_inp.draw(
                d2d,
                hits,
                "set_fast_decider_inp",
                fd_inp_r,
                "gemini-2.5-flash-lite",
                false,
                None,
                input,
            );
            let fd_save_clicked = draw_pill_btn(
                d2d,
                hits,
                "set_fast_decider_save",
                Rect::new(fd_inp_r.right() + 8.0, y + 26.0, fd_btn_w, 26.0),
                tr_s("Save", "Simpan"),
                false,
                None,
                input,
            );
            let fd_blurred = hits.prev_focused_input.as_deref() == Some("input:set_fast_decider_inp")
                && hits.focused_input.as_deref() != Some("input:set_fast_decider_inp");
            if fd_act.submitted || fd_save_clicked || fd_blurred {
                let val = state.fast_decider_inp.text.trim().to_string();
                if val != settings.ai_fast_decider_model {
                    patch_str(store, ui, "aiFastDeciderModel", &val);
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, engine_top, w, engine_h),
                12.0,
                state,
                &[
                    "dive_mode",
                    "ai_control_mode",
                    "ai_screen_stream",
                    "ai_private_window",
                    "ai_streaming_actions",
                    "ai_fast_decider",
                ],
                input.now_ms,
            );
            y = engine_top + engine_h + 14.0;

            // ── Dexter-1 0.8B Visual Pointer Card ───────────────────────────
            let need_starting_poll = state.dexter_status_loaded
                && state.dexter_status.server_starting
                && !state.dexter_status.server_reachable
                && input.now_ms.saturating_sub(state.dexter_last_poll_ms) >= 1_800;
            if !state.dexter_status_loaded || need_starting_poll {
                state.dexter_status_loaded = true;
                state.dexter_last_poll_ms = input.now_ms;
                let dex_c = Arc::clone(dexter);
                let url_c = settings.dexter_server_url.clone();
                let key_c = state.dexter_key_inp.text.trim().to_string();
                let u_c = ui.clone();
                rt.spawn_blocking(move || {
                    let snap = dex_c.snapshot_status(&url_c, &key_c);
                    u_c.send(UiEvent::DexterStatusUpdated(snap));
                });
            }

            y = group_label(d2d, inner.x, y, w, "Dexter-1 0.8B · Pointer Visual");
            let dex_top = y;
            let gpu = state.dexter_status.gpu.clone();
            let gpu_detected = !gpu.gpu_name.is_empty();
            let suitable = gpu.suitable_for_dexter;
            let installed = state.dexter_status.model_installed;
            let runtime_ok = state.dexter_status.runtime_installed;
            let srv_live = state.dexter_status.server_reachable;
            let srv_starting = state.dexter_status.server_starting;

            let dex_msg_line = if !state.dexter_dl_msg.is_empty() {
                state.dexter_dl_msg.clone()
            } else if !state.dexter_probe_msg.is_empty() {
                state.dexter_probe_msg.clone()
            } else {
                state.dexter_status.status_msg.clone()
            };
            let msg_extra_h = if dex_msg_line.is_empty() { 0.0 } else { 20.0 };

            let body_h = if !gpu_detected {
                44.0
            } else if suitable {
                if state.dexter_dl_active {
                    68.0
                } else if installed && runtime_ok {
                    186.0
                } else if installed {
                    78.0
                } else {
                    60.0
                }
            } else {
                let remote_h = if state.dexter_show_remote { 146.0 } else { 0.0 };
                82.0 + remote_h
            };
            let dex_card_h = 56.0 + body_h + msg_extra_h + 10.0;
            draw_card_box(d2d, Rect::new(inner.x, dex_top, w, dex_card_h));

            // Hardware readiness header badge + Refresh button
            let ref_r = Rect::new(inner.x + w - 36.0, y + 12.0, 24.0, 24.0);
            if draw_icon_btn(
                d2d,
                hits,
                "set_dexter_refresh",
                ref_r,
                IconId::Refresh,
                13.0,
                Color::white(0.66),
                Color::white(0.08),
                Some(tr_s("Re-check GPU & Dexter status", "Periksa ulang GPU & status Dexter")),
                input,
            ) {
                state.dexter_status_loaded = false;
                state.dexter_status.gpu.gpu_name.clear();
                state.dexter_probe_msg.clear();
            }

            let badge_w = (w - 60.0).max(160.0);
            let badge_r = Rect::new(inner.x + 12.0, y + 11.0, badge_w, 34.0);
            let (bg_col, bd_col, txt_col, badge_title, badge_sub) = if !gpu_detected {
                (
                    Color::white(0.045),
                    Color::white(0.10),
                    Color::white(0.76),
                    tr_s("Detecting GPU...", "Mendeteksi GPU...").to_string(),
                    tr_s(
                        "Checking VRAM and CUDA readiness for local Dexter-1 0.8B",
                        "Memeriksa VRAM dan dukungan CUDA untuk Dexter-1 0.8B lokal",
                    )
                    .to_string(),
                )
            } else if suitable {
                let vram_gb = gpu.vram_mb as f32 / 1024.0;
                let cuda_tag = if gpu.has_cuda_driver { " · CUDA" } else { "" };
                let title = format!("{} · {:.1} GB{}", gpu.gpu_name, vram_gb, cuda_tag);
                if gpu.recommended {
                    (
                        Color::rgba(52, 211, 153, 0.11),
                        Color::rgba(52, 211, 153, 0.30),
                        Color::rgb(110, 231, 183),
                        title,
                        tr_s("Recommended for local Dexter-1 0.8B", "Direkomendasikan untuk Dexter-1 0.8B lokal").to_string(),
                    )
                } else {
                    (
                        Color::rgba(56, 189, 248, 0.11),
                        Color::rgba(56, 189, 248, 0.30),
                        Color::rgb(125, 211, 252),
                        title,
                        tr_s("Suitable for local Dexter-1 0.8B", "Memadai untuk Dexter-1 0.8B lokal").to_string(),
                    )
                }
            } else {
                let vram_gb = gpu.vram_mb as f32 / 1024.0;
                let title = format!("{} · {:.1} GB", gpu.gpu_name, vram_gb);
                let reason = if gpu.reason.trim().is_empty() {
                    tr_s(
                        "GPU not suitable for local Dexter-1 0.8B — using UIA + Vision Cloud fallback",
                        "GPU tidak memadai untuk Dexter-1 0.8B lokal — otomatis pakai UIA + Vision Cloud fallback",
                    )
                    .to_string()
                } else {
                    gpu.reason.clone()
                };
                (
                    Color::rgba(251, 191, 36, 0.10),
                    Color::rgba(251, 191, 36, 0.28),
                    Color::rgb(252, 211, 77),
                    title,
                    reason,
                )
            };
            d2d.fill_rounded_rect(badge_r, 8.0, bg_col);
            d2d.stroke_rounded_rect(badge_r, 8.0, 1.0, bd_col);
            d2d.draw_text(
                &badge_title,
                Rect::new(badge_r.x + 10.0, badge_r.y + 3.0, badge_r.w - 20.0, 15.0),
                &TextStyle::default().size(11.0).semibold().color(txt_col).vcenter().ellipsis(),
            );
            d2d.draw_text(
                &badge_sub,
                Rect::new(badge_r.x + 10.0, badge_r.y + 18.0, badge_r.w - 20.0, 13.0),
                &TextStyle::default().size(9.6).color(Color::white(0.58)).vcenter().ellipsis(),
            );
            y += 56.0;

            if !gpu_detected {
                d2d.draw_text(
                    tr_s("Reading DXGI adapter info...", "Membaca informasi adapter DXGI..."),
                    Rect::new(inner.x + 12.0, y + 6.0, w - 24.0, 20.0),
                    &TextStyle::default().size(10.5).color(Color::white(0.46)).vcenter(),
                );
                y += 44.0;
            } else if suitable {
                if state.dexter_dl_active {
                    let stage_lbl = if state.dexter_dl_stage.is_empty() {
                        tr_s("Downloading Dexter-1 0.8B...", "Mengunduh Dexter-1 0.8B...").to_string()
                    } else {
                        state.dexter_dl_stage.clone()
                    };
                    let mb_txt = if state.dexter_dl_total_mb > 0.1 {
                        format!(
                            "{:.0} / {:.0} MB ({:.0}%)",
                            state.dexter_dl_mb,
                            state.dexter_dl_total_mb,
                            state.dexter_dl_pct.clamp(0.0, 1.0) * 100.0
                        )
                    } else {
                        format!("{:.0} MB", state.dexter_dl_mb)
                    };
                    d2d.draw_text(
                        &stage_lbl,
                        Rect::new(inner.x + 12.0, y + 2.0, (w - 130.0).max(120.0), 17.0),
                        &TextStyle::default().size(11.0).medium().color(Color::white(0.90)).vcenter().ellipsis(),
                    );
                    d2d.draw_text(
                        &mb_txt,
                        Rect::new(inner.x + w - 122.0, y + 2.0, 110.0, 17.0),
                        &TextStyle::default().size(10.0).color(Color::rgb(125, 211, 252)).right().vcenter(),
                    );
                    let bar_r = Rect::new(inner.x + 12.0, y + 24.0, w - 104.0, 6.0);
                    d2d.fill_rounded_rect(bar_r, 3.0, Color::white(0.10));
                    let fill_w = (bar_r.w * state.dexter_dl_pct.clamp(0.02, 1.0)).max(6.0);
                    d2d.fill_rounded_rect(Rect::new(bar_r.x, bar_r.y, fill_w, bar_r.h), 3.0, Color::rgb(56, 189, 248));
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_cancel_dl",
                        Rect::new(inner.x + w - 82.0, y + 16.0, 70.0, 22.0),
                        tr_s("Cancel", "Batal"),
                        false,
                        None,
                        input,
                    ) {
                        dexter.cancel_download();
                    }
                    y += 68.0;
                } else if installed && runtime_ok {
                    let (dot_col, state_lbl) = if srv_live {
                        (Color::rgb(52, 211, 153), tr_s("Server Active · Ready", "Server Aktif · Siap Pakai"))
                    } else if srv_starting {
                        (Color::rgb(245, 158, 11), tr_s("Starting CUDA Server...", "Menyalakan Server CUDA..."))
                    } else {
                        (Color::white(0.45), tr_s("Installed · Server Stopped", "Terpasang · Server Mati"))
                    };
                    d2d.fill_circle(inner.x + 18.0, y + 11.0, 3.8, dot_col);
                    let size_lbl = format!(
                        "{} ({:.0} MB)",
                        state_lbl,
                        state.dexter_status.model_size_mb
                    );
                    d2d.draw_text(
                        &size_lbl,
                        Rect::new(inner.x + 28.0, y, (w - 220.0).max(120.0), 22.0),
                        &TextStyle::default().size(10.8).medium().color(dot_col).vcenter().ellipsis(),
                    );
                    let action_btn_r = Rect::new(inner.x + w - 208.0, y - 1.0, 96.0, 22.0);
                    if srv_starting && !srv_live {
                        d2d.fill_rounded_rect(action_btn_r, 11.0, Color::rgba(245, 158, 11, 0.14));
                        d2d.stroke_rounded_rect(
                            action_btn_r,
                            11.0,
                            1.0,
                            Color::rgba(245, 158, 11, 0.36),
                        );
                        d2d.draw_text(
                            tr_s("Starting...", "Menyalakan..."),
                            action_btn_r,
                            &TextStyle::default()
                                .size(10.2)
                                .medium()
                                .color(Color::rgb(252, 211, 77))
                                .center()
                                .vcenter()
                                .ellipsis(),
                        );
                    } else if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_start_stop",
                        action_btn_r,
                        if srv_live {
                            tr_s("Stop Server", "Hentikan")
                        } else {
                            tr_s("Start Server", "Jalankan")
                        },
                        false,
                        None,
                        input,
                    ) {
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        let url_val = settings.dexter_server_url.clone();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        if srv_live {
                            dex_c.stop_local_server();
                            state.dexter_status.server_reachable = false;
                            state.dexter_status.server_starting = false;
                            state.dexter_probe_msg = tr_s("Local Dexter server stopped.", "Server Dexter lokal dihentikan.").to_string();
                            state.dexter_status_loaded = false;
                        } else {
                            state.dexter_status.server_starting = true;
                            state.dexter_last_poll_ms = input.now_ms;
                            state.dexter_probe_msg = tr_s("Starting CUDA Dexter server...", "Menyalakan server CUDA Dexter...").to_string();
                            rt.spawn_blocking(move || {
                                let port = crate::backend::dexter::parse_dexter_port(&url_val);
                                let start_res = dex_c.ensure_local_server_running_with_ui(
                                    port,
                                    Some((u_c.clone(), url_val.clone(), key_val.clone())),
                                );
                                let mut snap = dex_c.snapshot_status(&url_val, &key_val);
                                if let Err(err) = start_res {
                                    snap.server_starting = false;
                                    snap.status_msg = err;
                                }
                                u_c.send(UiEvent::DexterStatusUpdated(snap));
                            });
                        }
                    }
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_delete",
                        Rect::new(inner.x + w - 106.0, y - 1.0, 94.0, 22.0),
                        tr_s("Uninstall", "Hapus"),
                        false,
                        None,
                        input,
                    ) {
                        match dexter.delete_model() {
                            Ok(()) => {
                                patch_bool(store, ui, "dexterEnabled", false);
                                state.dexter_dl_msg = tr_s("Dexter uninstalled.", "Dexter dihapus.").to_string();
                                state.dexter_status_loaded = false;
                            }
                            Err(e) => {
                                state.dexter_dl_msg = e;
                            }
                        }
                    }
                    y += 30.0;
                    if let Some(v) = grouped_toggle_row(
                        d2d,
                        hits,
                        "set_dexter_en",
                        Rect::new(inner.x, y, w, 40.0),
                        tr_s("Enable Dexter-1 0.8B", "Aktifkan Dexter-1 0.8B"),
                        None,
                        settings.dexter_enabled,
                        false,
                        input,
                    ) {
                        patch_bool(store, ui, "dexterEnabled", v);
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        let url_val = settings.dexter_server_url.clone();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        if v {
                            if !srv_live && !srv_starting {
                                state.dexter_status.server_starting = true;
                                state.dexter_last_poll_ms = input.now_ms;
                                state.dexter_probe_msg = tr_s(
                                    "Starting CUDA Dexter server...",
                                    "Menyalakan server CUDA Dexter...",
                                )
                                .to_string();
                            }
                            rt.spawn_blocking(move || {
                                let port = crate::backend::dexter::parse_dexter_port(&url_val);
                                let start_res = dex_c.ensure_local_server_running_with_ui(
                                    port,
                                    Some((u_c.clone(), url_val.clone(), key_val.clone())),
                                );
                                let mut snap = dex_c.snapshot_status(&url_val, &key_val);
                                if let Err(err) = start_res {
                                    snap.server_starting = false;
                                    snap.status_msg = err;
                                }
                                u_c.send(UiEvent::DexterStatusUpdated(snap));
                            });
                        } else {
                            dex_c.stop_local_server();
                            state.dexter_status.server_reachable = false;
                            state.dexter_status.server_starting = false;
                            state.dexter_probe_msg.clear();
                            state.dexter_status_loaded = false;
                        }
                    }
                    y += 40.0;
                    if let Some(v) = grouped_toggle_row(
                        d2d,
                        hits,
                        "set_dexter_auto",
                        Rect::new(inner.x, y, w, 40.0),
                        tr_s("Auto-start local server", "Auto-start server lokal"),
                        None,
                        settings.dexter_auto_start,
                        false,
                        input,
                    ) {
                        patch_bool(store, ui, "dexterAutoStart", v);
                    }
                    y += 44.0;
                    d2d.draw_text(
                        "Server URL",
                        Rect::new(inner.x + 12.0, y, 74.0, 26.0),
                        &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter(),
                    );
                    let url_r = Rect::new(inner.x + 88.0, y, (w - 204.0).max(120.0), 26.0);
                    let url_act = state.dexter_url_inp.draw(
                        d2d,
                        hits,
                        "set_dexter_url",
                        url_r,
                        "ws://127.0.0.1:8765/ws",
                        false,
                        None,
                        input,
                    );
                    let test_clicked = draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_probe",
                        Rect::new(url_r.right() + 8.0, y, 96.0, 26.0),
                        tr_s("Test Conn", "Tes Koneksi"),
                        false,
                        None,
                        input,
                    );
                    if url_act.submitted || test_clicked {
                        let url_val = state.dexter_url_inp.text.trim().to_string();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        patch_str(store, ui, "dexterServerUrl", &url_val);
                        let _ = store.write_dexter_api_key(Some(ui), &key_val);
                        state.dexter_probe_msg = tr_s("Probing Dexter server...", "Menguji koneksi Dexter...").to_string();
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        rt.spawn_blocking(move || {
                            let snap = dex_c.probe_and_snapshot(&url_val, &key_val);
                            u_c.send(UiEvent::DexterStatusUpdated(snap));
                        });
                    }
                    y += 72.0;
                } else if installed {
                    // Weights are already downloaded, but CUDA server runtime isn't set up yet!
                    d2d.draw_text(
                        tr_s(
                            "Model weights downloaded — 1 click to install CUDA server & auto-activate (no re-download).",
                            "Bobot model sudah terunduh — 1 klik untuk pasang runtime CUDA & aktif otomatis (tanpa unduh ulang).",
                        ),
                        Rect::new(inner.x + 12.0, y, w - 24.0, 24.0),
                        &TextStyle::default().size(10.2).color(Color::rgb(252, 211, 77)).vcenter().ellipsis(),
                    );
                    if draw_primary_btn(
                        d2d,
                        hits,
                        "set_dexter_setup_rt",
                        Rect::new(inner.x + 12.0, y + 30.0, 224.0, 28.0),
                        tr_s("Setup Runtime & Activate", "Siapkan Runtime & Aktifkan"),
                        input,
                    ) {
                        state.dexter_dl_active = true;
                        state.dexter_dl_stage = tr_s("Preparing CUDA runtime...", "Menyiapkan runtime CUDA...").to_string();
                        state.dexter_dl_pct = 0.55;
                        state.dexter_dl_mb = 0.0;
                        state.dexter_dl_total_mb = 0.0;
                        state.dexter_dl_msg.clear();
                        dexter.start_download(ui.clone(), rt);
                    }
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_delete",
                        Rect::new(inner.x + w - 106.0, y + 31.0, 94.0, 26.0),
                        tr_s("Delete", "Hapus"),
                        false,
                        None,
                        input,
                    ) {
                        match dexter.delete_model() {
                            Ok(()) => {
                                state.dexter_dl_msg = tr_s("Dexter model deleted.", "Model Dexter dihapus.").to_string();
                                state.dexter_status_loaded = false;
                            }
                            Err(e) => {
                                state.dexter_dl_msg = e;
                            }
                        }
                    }
                    y += 78.0;
                } else {
                    if draw_primary_btn(
                        d2d,
                        hits,
                        "set_dexter_dl",
                        Rect::new(inner.x + 12.0, y + 4.0, 214.0, 28.0),
                        tr_s("Install Dexter-1 0.8B (Auto)", "Install Dexter-1 0.8B (Otomatis)"),
                        input,
                    ) {
                        state.dexter_dl_active = true;
                        state.dexter_dl_stage = tr_s("Preparing install...", "Menyiapkan instalasi...").to_string();
                        state.dexter_dl_pct = 0.0;
                        state.dexter_dl_mb = 0.0;
                        state.dexter_dl_total_mb = 1600.0;
                        state.dexter_dl_msg.clear();
                        dexter.start_download(ui.clone(), rt);
                    }
                    d2d.draw_text(
                        tr_s("Weights + CUDA server auto-start", "Bobot + server CUDA auto-aktif"),
                        Rect::new(inner.x + 236.0, y + 4.0, (w - 248.0).max(80.0), 28.0),
                        &TextStyle::default().size(10.2).color(Color::white(0.46)).vcenter().ellipsis(),
                    );
                    y += 60.0;
                }
            } else {
                // Low GPU: visibly disable local download, offer collapsible Remote Server section
                let dis_r = Rect::new(inner.x + 12.0, y + 2.0, 184.0, 26.0);
                d2d.fill_rounded_rect(dis_r, 13.0, Color::white(0.05));
                d2d.stroke_rounded_rect(dis_r, 13.0, 1.0, Color::white(0.08));
                d2d.draw_text(
                    tr_s("Local Download Disabled", "Download Lokal Dinonaktifkan"),
                    dis_r.inset(8.0, 0.0),
                    &TextStyle::default().size(10.4).medium().color(Color::white(0.36)).center().vcenter().ellipsis(),
                );
                d2d.draw_text(
                    tr_s("Vision Cloud fallback stays active", "Fallback Vision Cloud tetap aktif"),
                    Rect::new(dis_r.right() + 10.0, y + 2.0, (w - 220.0).max(80.0), 26.0),
                    &TextStyle::default().size(10.0).color(Color::white(0.44)).vcenter().ellipsis(),
                );
                y += 38.0;

                let col_r = Rect::new(inner.x + 12.0, y, w - 24.0, 30.0);
                let col_h = hits.register("set_dexter_remote_toggle", col_r, CursorKind::Pointer, None, input);
                d2d.fill_rounded_rect(col_r, 8.0, Color::white(if col_h.hovered { 0.06 } else { 0.035 }));
                d2d.draw_icon(
                    if state.dexter_show_remote { IconId::ChevronDown } else { IconId::ChevronRight },
                    Rect::new(col_r.x + 10.0, col_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.60),
                    1.8,
                    1.0,
                );
                d2d.draw_text(
                    tr_s("Server Remote (RunPod / LAN)", "Server Remote (RunPod / LAN)"),
                    Rect::new(col_r.x + 26.0, col_r.y, col_r.w - 34.0, col_r.h),
                    &TextStyle::default().size(11.0).medium().color(Color::white(0.84)).vcenter(),
                );
                if col_h.clicked {
                    state.dexter_show_remote = !state.dexter_show_remote;
                }
                y += 44.0;

                if state.dexter_show_remote {
                    d2d.draw_text(
                        "Server URL",
                        Rect::new(inner.x + 12.0, y, 76.0, 26.0),
                        &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter(),
                    );
                    state.dexter_url_inp.draw(
                        d2d,
                        hits,
                        "set_dexter_remote_url",
                        Rect::new(inner.x + 90.0, y, (w - 102.0).max(120.0), 26.0),
                        "ws://host:8765/ws",
                        false,
                        None,
                        input,
                    );
                    y += 32.0;
                    d2d.draw_text(
                        "API Key",
                        Rect::new(inner.x + 12.0, y, 76.0, 26.0),
                        &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter(),
                    );
                    state.dexter_key_inp.draw(
                        d2d,
                        hits,
                        "set_dexter_remote_key",
                        Rect::new(inner.x + 90.0, y, (w - 102.0).max(120.0), 26.0),
                        tr_s("Optional bearer key", "Bearer key opsional"),
                        true,
                        None,
                        input,
                    );
                    y += 34.0;
                    if let Some(v) = grouped_toggle_row(
                        d2d,
                        hits,
                        "set_dexter_remote_en",
                        Rect::new(inner.x, y, w, 36.0),
                        tr_s("Enable Dexter-1 (Remote)", "Aktifkan Dexter-1"),
                        None,
                        settings.dexter_enabled,
                        false,
                        input,
                    ) {
                        patch_bool(store, ui, "dexterEnabled", v);
                    }
                    y += 40.0;
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_remote_probe",
                        Rect::new(inner.x + 12.0, y, 152.0, 26.0),
                        tr_s("Save & Test Connection", "Simpan & Tes Koneksi"),
                        false,
                        None,
                        input,
                    ) {
                        let url_val = state.dexter_url_inp.text.trim().to_string();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        patch_str(store, ui, "dexterServerUrl", &url_val);
                        let _ = store.write_dexter_api_key(Some(ui), &key_val);
                        state.dexter_probe_msg = tr_s("Probing remote Dexter...", "Menguji Dexter remote...").to_string();
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        rt.spawn_blocking(move || {
                            let snap = dex_c.probe_and_snapshot(&url_val, &key_val);
                            u_c.send(UiEvent::DexterStatusUpdated(snap));
                        });
                    }
                    y += 40.0;
                }
            }

            if !dex_msg_line.is_empty() {
                let is_ok = dex_msg_line.contains("siap")
                    || dex_msg_line.contains("ready")
                    || dex_msg_line.contains("OK")
                    || dex_msg_line.contains("✓")
                    || dex_msg_line.contains("terhubung");
                d2d.draw_text(
                    &dex_msg_line,
                    Rect::new(inner.x + 12.0, y, w - 24.0, 18.0),
                    &TextStyle::default()
                        .size(10.2)
                        .color(if is_ok {
                            Color::rgb(110, 231, 183)
                        } else {
                            Color::rgb(252, 211, 77)
                        })
                        .vcenter()
                        .ellipsis(),
                );
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, dex_top, w, dex_card_h),
                12.0,
                state,
                &["dexter", "dexter_gpu", "dexter_remote"],
                input.now_ms,
            );
            y = dex_top + dex_card_h + 14.0;
        }

        SettingsSection::Voice => {
            if state.voice_dropdown_open
                && state.recording_hotkey.is_none()
                && input.keys.iter().any(|k| k.vk == VK_ESCAPE)
            {
                state.voice_dropdown_open = false;
            }
            if state.realtime_voice_dropdown_open
                && state.recording_hotkey.is_none()
                && input.keys.iter().any(|k| k.vk == VK_ESCAPE)
            {
                state.realtime_voice_dropdown_open = false;
            }

            // ── Live Voice & Realtime Duplex Card ───────────────────────────
            y = group_label(d2d, inner.x, y, w, "Live Voice & Realtime Duplex");
            let rt_top = y;
            let is_duplex = settings.live_voice_engine == "realtime_duplex";
            let is_gemini_rt = !settings.realtime_provider.eq_ignore_ascii_case("openai");
            let rt_voices: &[&str] = if is_gemini_rt {
                &["Aoede", "Puck", "Charon", "Kore", "Fenrir"]
            } else {
                &["alloy", "ash", "coral", "verse"]
            };
            let rt_dd_h = if is_duplex && state.realtime_voice_dropdown_open {
                rt_voices.len() as f32 * 26.0 + 10.0
            } else {
                0.0
            };
            let rt_card_h = if is_duplex {
                96.0 + 258.0 + rt_dd_h
            } else {
                96.0
            };
            draw_card_box(d2d, Rect::new(inner.x, rt_top, w, rt_card_h));

            // Engine segmented toggle
            d2d.draw_text(
                tr_s("Engine", "Mesin Suara"),
                Rect::new(inner.x + 12.0, y + 10.0, 96.0, 26.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            let eng_seg_w = (w - 118.0).clamp(220.0, 380.0);
            if let Some(eng) = draw_segmented(
                d2d,
                hits,
                "set_live_voice_eng",
                Rect::new(inner.x + w - eng_seg_w - 12.0, y + 10.0, eng_seg_w, 26.0),
                &[
                    ("local", tr_s("Local (Whisper + TTS)", "Lokal (Whisper + TTS)")),
                    ("realtime_duplex", "Realtime Duplex (Live API)"),
                ],
                &settings.live_voice_engine,
                None,
                input,
            ) {
                patch_str(store, ui, "liveVoiceEngine", &eng);
                if eng != "realtime_duplex" {
                    state.realtime_voice_dropdown_open = false;
                }
            }
            y += 46.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_rt_barge_in",
                Rect::new(inner.x, y, w, 48.0),
                tr_s("Barge-in (Interrupt Speech)", "Barge-in (Potong suara saat bicara)"),
                Some(tr_s(
                    "Applies to both Local Live Voice and Realtime Duplex",
                    "Berlaku untuk Live Voice Lokal maupun Realtime Duplex",
                )),
                settings.realtime_barge_in,
                false,
                input,
            ) {
                patch_bool(store, ui, "realtimeBargeIn", v);
            }
            y += 48.0;

            if is_duplex {
                d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
                d2d.draw_text(
                    "Provider",
                    Rect::new(inner.x + 12.0, y + 10.0, 74.0, 26.0),
                    &TextStyle::default().size(11.5).medium().color(Color::white(0.88)).vcenter(),
                );
                let prov_seg_w = (w - 98.0).clamp(190.0, 260.0);
                if let Some(prov) = draw_segmented(
                    d2d,
                    hits,
                    "set_rt_provider",
                    Rect::new(inner.x + w - prov_seg_w - 12.0, y + 10.0, prov_seg_w, 26.0),
                    &[("gemini", "Gemini Live"), ("openai", "OpenAI Realtime")],
                    &settings.realtime_provider,
                    None,
                    input,
                ) {
                    let (def_model, def_voice) = if prov == "openai" {
                        ("gpt-4o-realtime-preview", "alloy")
                    } else {
                        ("gemini-2.5-flash-native-audio-preview-12-2025", "Aoede")
                    };
                    let mut m = Map::new();
                    m.insert("realtimeProvider".to_string(), Value::String(prov));
                    m.insert("realtimeModel".to_string(), Value::String(def_model.to_string()));
                    m.insert("realtimeVoiceName".to_string(), Value::String(def_voice.to_string()));
                    store.patch_settings(Some(ui), m);
                    state.realtime_model_inp.set_text(def_model);
                    state.realtime_voice_dropdown_open = false;
                }
                y += 46.0;

                // Cached API Key readiness pill (zero decryption per frame!)
                let key_ready = if is_gemini_rt {
                    !state.gemini_key_inp.text.trim().is_empty()
                        || !settings.dn_gemini_key_sealed.is_empty()
                        || !settings.dn_gemini_key.is_empty()
                } else {
                    !state.openai_key_inp.text.trim().is_empty()
                        || !settings.dn_openai_key_sealed.is_empty()
                        || !settings.dn_openai_key.is_empty()
                };
                let pill_r = Rect::new(inner.x + 12.0, y + 2.0, (w - 134.0).max(120.0), 24.0);
                d2d.fill_rounded_rect(
                    pill_r,
                    12.0,
                    if key_ready {
                        Color::rgba(52, 211, 153, 0.11)
                    } else {
                        Color::rgba(251, 191, 36, 0.11)
                    },
                );
                d2d.stroke_rounded_rect(
                    pill_r,
                    12.0,
                    1.0,
                    if key_ready {
                        Color::rgba(52, 211, 153, 0.30)
                    } else {
                        Color::rgba(251, 191, 36, 0.30)
                    },
                );
                let key_txt = if key_ready {
                    if is_gemini_rt {
                        tr_s("Gemini API Key ready", "API Key Gemini siap")
                    } else {
                        tr_s("OpenAI API Key ready", "API Key OpenAI siap")
                    }
                } else if is_gemini_rt {
                    tr_s("Gemini API Key not set", "API Key Gemini belum diatur")
                } else {
                    tr_s("OpenAI API Key not set", "API Key OpenAI belum diatur")
                };
                d2d.draw_text(
                    key_txt,
                    pill_r.inset(10.0, 0.0),
                    &TextStyle::default()
                        .size(10.2)
                        .medium()
                        .color(if key_ready {
                            Color::rgb(110, 231, 183)
                        } else {
                            Color::rgb(252, 211, 77)
                        })
                        .vcenter()
                        .ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_rt_goto_key",
                    Rect::new(inner.x + w - 114.0, y + 2.0, 102.0, 24.0),
                    tr_s("Set API Key", "Atur API Key"),
                    false,
                    None,
                    input,
                ) {
                    state.section = SettingsSection::Assistant;
                    state.ai_provider_tab = if is_gemini_rt { 0 } else { 1 };
                    state.search_highlight_key = Some("ai_api_key".to_string());
                    state.search_highlight_until_ms = input.now_ms + 1_500;
                    state.pending_scroll_y = Some(0.42 * state.measured_h[sec_index(SettingsSection::Assistant)]);
                    state.realtime_voice_dropdown_open = false;
                }
                y += 34.0;

                // Model input
                d2d.draw_text(
                    "Model",
                    Rect::new(inner.x + 12.0, y, 54.0, 26.0),
                    &TextStyle::default().size(11.0).color(Color::white(0.76)).vcenter(),
                );
                let rm_btn_w = 62.0;
                let rm_r = Rect::new(inner.x + 68.0, y, (w - 80.0 - rm_btn_w - 8.0).max(120.0), 26.0);
                let rm_act = state.realtime_model_inp.draw(
                    d2d,
                    hits,
                    "set_rt_model_inp",
                    rm_r,
                    if is_gemini_rt {
                        "gemini-2.5-flash-native-audio-preview-12-2025"
                    } else {
                        "gpt-4o-realtime-preview"
                    },
                    false,
                    None,
                    input,
                );
                let rm_save = draw_pill_btn(
                    d2d,
                    hits,
                    "set_rt_model_save",
                    Rect::new(rm_r.right() + 8.0, y, rm_btn_w, 26.0),
                    tr_s("Save", "Simpan"),
                    false,
                    None,
                    input,
                );
                let rm_blurred = hits.prev_focused_input.as_deref() == Some("input:set_rt_model_inp")
                    && hits.focused_input.as_deref() != Some("input:set_rt_model_inp");
                if rm_act.submitted || rm_save || rm_blurred {
                    let mv = state.realtime_model_inp.text.trim().to_string();
                    if !mv.is_empty() && mv != settings.realtime_model {
                        patch_str(store, ui, "realtimeModel", &mv);
                    }
                }
                y += 34.0;

                // Voice dropdown
                d2d.draw_text(
                    tr_s("Voice", "Suara"),
                    Rect::new(inner.x + 12.0, y, 54.0, 26.0),
                    &TextStyle::default().size(11.0).color(Color::white(0.76)).vcenter(),
                );
                let vdd_r = Rect::new(inner.x + 68.0, y, (w - 80.0).max(140.0), 26.0);
                let vdd_h = hits.register("set_rt_voice_dd", vdd_r, CursorKind::Pointer, None, input);
                d2d.fill_rounded_rect(vdd_r, 8.0, Color::white(if vdd_h.hovered { 0.075 } else { 0.048 }));
                d2d.stroke_rounded_rect(
                    vdd_r,
                    8.0,
                    1.0,
                    if state.realtime_voice_dropdown_open {
                        Color::rgba(56, 189, 248, 0.50)
                    } else {
                        Color::white(0.10)
                    },
                );
                d2d.draw_text(
                    &settings.realtime_voice_name,
                    Rect::new(vdd_r.x + 10.0, vdd_r.y, vdd_r.w - 30.0, vdd_r.h),
                    &TextStyle::default().size(11.2).medium().color(Color::white(0.92)).vcenter().ellipsis(),
                );
                d2d.draw_icon(
                    IconId::ChevronDown,
                    Rect::new(vdd_r.right() - 20.0, vdd_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.55),
                    1.8,
                    1.0,
                );
                if vdd_h.clicked {
                    state.realtime_voice_dropdown_open = !state.realtime_voice_dropdown_open;
                }
                y += 32.0;

                if state.realtime_voice_dropdown_open {
                    let panel_r = Rect::new(inner.x + 68.0, y, (w - 80.0).max(140.0), rt_voices.len() as f32 * 26.0 + 6.0);
                    d2d.fill_rounded_rect(panel_r, 8.0, Color::rgb(16, 18, 24));
                    d2d.stroke_rounded_rect(panel_r, 8.0, 1.0, Color::white(0.12));
                    let mut iy = panel_r.y + 3.0;
                    for vn in rt_voices {
                        let ir = Rect::new(panel_r.x + 3.0, iy, panel_r.w - 6.0, 26.0);
                        let ih = hits.register(format!("set_rt_vopt_{}", vn), ir, CursorKind::Pointer, None, input);
                        let sel = settings.realtime_voice_name.eq_ignore_ascii_case(vn);
                        if sel || ih.hovered {
                            d2d.fill_rounded_rect(ir, 6.0, Color::white(if sel { 0.11 } else { 0.06 }));
                        }
                        d2d.draw_text(
                            vn,
                            ir.inset(9.0, 0.0),
                            &TextStyle::default()
                                .size(11.0)
                                .color(Color::white(if sel { 0.96 } else { 0.78 }))
                                .vcenter(),
                        );
                        if ih.clicked {
                            patch_str(store, ui, "realtimeVoiceName", vn);
                            state.realtime_voice_dropdown_open = false;
                        }
                        iy += 26.0;
                    }
                    y += rt_dd_h;
                }

                y += 6.0;
                d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_rt_hybrid_router",
                    Rect::new(inner.x, y, w, 48.0),
                    tr_s("SelaBar Router Executor (Hybrid)", "Executor Router SelaBar (Hybrid)"),
                    Some(tr_s(
                        "Live API handles voice (STT+TTS); SelaBar Router + Dexter-1 runs actions",
                        "Live API hanya suara (STT+TTS); aksi desktop dijalankan Router SelaBar + Dexter-1",
                    )),
                    settings.realtime_use_router_executor,
                    false,
                    input,
                ) {
                    patch_bool(store, ui, "realtimeUseRouterExecutor", v);
                }
                y += 48.0;
                d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_rt_send_screen",
                    Rect::new(inner.x, y, w, 48.0),
                    tr_s("Send Screen Frames (Native Mode)", "Kirim Frame Layar (Mode Native)"),
                    Some(tr_s(
                        "Only streams frames when Hybrid is OFF (saves AI Studio quota)",
                        "Hanya mengirim layar saat Hybrid nonaktif (lebih hemat kuota AI Studio)",
                    )),
                    settings.realtime_send_screen,
                    false,
                    input,
                ) {
                    patch_bool(store, ui, "realtimeSendScreen", v);
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, rt_top, w, rt_card_h),
                12.0,
                state,
                &[
                    "live_voice_engine",
                    "realtime_barge_in",
                    "realtime_provider",
                    "realtime_model",
                    "realtime_use_router_executor",
                    "realtime_send_screen",
                ],
                input.now_ms,
            );
            y = rt_top + rt_card_h + 14.0;

            let stt_detail = if let Some(lbl) = state.whisper_backend_lbl.as_deref() {
                format!("Local runtime ready ({})", lbl)
            } else {
                "Voice model not installed — download CPU or CUDA below".to_string()
            };
            let tts_detail = format!("Active voice: {}", voice_mgr.active_voice_label());

            let all_voices = voice_mgr.voice_infos();
            let mut voice_opts: Vec<(String, String, String, &'static str, bool)> =
                Vec::with_capacity(all_voices.len() + 1);
            voice_opts.push((
                "auto".to_string(),
                "Auto (Gadis Neural)".to_string(),
                "Auto (Neural)".to_string(),
                "Auto-Fallback",
                true,
            ));
            for v in all_voices.iter().filter(|v| v.is_edge_neural()) {
                voice_opts.push((
                    v.id.clone(),
                    format!("{} ({})", v.name, v.language),
                    v.name.clone(),
                    "Neural • Fallback",
                    true,
                ));
            }
            for v in all_voices.iter().filter(|v| v.is_local_neural()) {
                voice_opts.push((
                    v.id.clone(),
                    format!("{} ({})", v.name, v.language),
                    v.name.clone(),
                    "Local Neural",
                    true,
                ));
            }
            for v in all_voices
                .iter()
                .filter(|v| !v.is_edge_neural() && !v.is_local_neural())
            {
                let short = v
                    .name
                    .replace("Microsoft ", "")
                    .replace(" Desktop", "")
                    .trim()
                    .to_string();
                let full_lbl = if v.language.is_empty() {
                    short.clone()
                } else {
                    format!("{} ({})", short, v.language)
                };
                voice_opts.push((
                    v.id.clone(),
                    full_lbl,
                    format!("{} (Offline)", short),
                    "Offline",
                    false,
                ));
            }

            let selected_idx = voice_opts
                .iter()
                .position(|(id, lbl, _, _, _)| {
                    *id == settings.tts_voice || lbl.eq_ignore_ascii_case(&settings.tts_voice)
                })
                .unwrap_or(0);
            let selected_short = voice_opts[selected_idx].2.clone();

            let has_id_voice = voice_mgr.has_indonesian_voice();
            let row2_h = if !has_id_voice { 32.0 } else { 0.0 };
            let msg_h = if state.mic_test_msg.is_empty() { 0.0 } else { 22.0 };
            let local_msg_h = if state.local_tts_msg.is_empty() { 0.0 } else { 20.0 };
            let act_h = 44.0 + row2_h + msg_h + local_msg_h;
            let voice_dd_open = state.voice_dropdown_open;
            let dd_item_h = 30.0_f32;
            let dd_panel_h = 10.0 + (voice_opts.len() as f32) * dd_item_h;
            let dd_block_h = if voice_dd_open {
                dd_panel_h + 8.0
            } else {
                0.0
            };
            let card_h = 5.0 * 48.0 + dd_block_h + act_h;
            draw_card_box(d2d, Rect::new(inner.x, y, w, card_h));

            // Row 1: Balasan Suara (TTS) toggle
            let row1_r = Rect::new(inner.x, y, w, 48.0);
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_tts_en",
                row1_r,
                "Voice Replies (TTS)",
                Some(&tts_detail),
                settings.dn_voice_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "dnVoiceEnabled", v);
            }
            y += 48.0;

            // Row 2: Suara Utama inline dropdown selector
            let dd_row_r = Rect::new(inner.x, y, w, 48.0);
            d2d.draw_line(
                dd_row_r.x + 12.0,
                dd_row_r.y,
                dd_row_r.right() - 12.0,
                dd_row_r.y,
                1.0,
                Color::white(0.06),
            );
            let dd_h = hits.register(
                "set_voice_dropdown_toggle",
                dd_row_r,
                CursorKind::Pointer,
                None,
                input,
            );
            if dd_h.hovered {
                d2d.fill_rounded_rect(dd_row_r.inset(2.0, 2.0), 8.0, Color::white(0.03));
            }
            let dd_box_w = 164.0_f32;
            let dd_text_w = (dd_row_r.w - dd_box_w - 32.0).max(90.0);
            d2d.draw_text(
                "Primary Voice",
                Rect::new(dd_row_r.x + 12.0, dd_row_r.y + 7.0, dd_text_w, 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                "Automatically falls back to offline voice when offline",
                Rect::new(dd_row_r.x + 12.0, dd_row_r.y + 24.0, dd_text_w, 15.0),
                &TextStyle::default()
                    .size(10.2)
                    .color(Color::white(0.44))
                    .vcenter()
                    .ellipsis(),
            );
            let dd_btn = Rect::new(
                dd_row_r.right() - dd_box_w - 12.0,
                dd_row_r.center_y() - 14.0,
                dd_box_w,
                28.0,
            );
            d2d.fill_rounded_rect(
                dd_btn,
                8.0,
                Color::white(if dd_h.hovered || state.voice_dropdown_open {
                    0.12
                } else {
                    0.075
                }),
            );
            d2d.stroke_rounded_rect(
                dd_btn,
                8.0,
                1.0,
                if state.voice_dropdown_open {
                    accent.with_alpha(0.65)
                } else {
                    Color::white(0.14)
                },
            );
            d2d.draw_text(
                &selected_short,
                Rect::new(dd_btn.x + 10.0, dd_btn.y, dd_btn.w - 28.0, dd_btn.h),
                &TextStyle::default()
                    .size(11.0)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_icon(
                IconId::ChevronDown,
                Rect::new(dd_btn.right() - 19.0, dd_btn.center_y() - 6.0, 12.0, 12.0),
                Color::white(0.75),
                1.8,
                1.0,
            );
            if dd_h.clicked {
                state.voice_dropdown_open = !state.voice_dropdown_open;
            }
            y += 48.0;

            if voice_dd_open {
                let panel = Rect::new(inner.x + 12.0, y + 2.0, w - 24.0, dd_panel_h);
                d2d.fill_rounded_rect(panel, 10.0, Color::rgba(14, 16, 22, 0.96));
                d2d.stroke_rounded_rect(panel, 10.0, 1.0, Color::white(0.14));

                for (oi, (opt_id, opt_label, _short, badge, is_neural)) in
                    voice_opts.iter().enumerate()
                {
                    let opt_r = Rect::new(
                        panel.x + 5.0,
                        panel.y + 5.0 + oi as f32 * dd_item_h,
                        panel.w - 10.0,
                        dd_item_h - 2.0,
                    );
                    let selected = oi == selected_idx;
                    let oh = hits.register(
                        format!("set_voice_opt_{}", oi),
                        opt_r,
                        CursorKind::Pointer,
                        None,
                        input,
                    );
                    if selected {
                        d2d.fill_rounded_rect(opt_r, 7.0, accent.with_alpha(0.16));
                    } else if oh.hovered {
                        d2d.fill_rounded_rect(opt_r, 7.0, Color::white(0.06));
                    }

                    if selected {
                        d2d.draw_icon(
                            IconId::Check,
                            Rect::new(opt_r.x + 8.0, opt_r.center_y() - 5.5, 11.0, 11.0),
                            accent,
                            2.0,
                            1.0,
                        );
                    }

                    let badge_w = 96.0_f32;
                    let lbl_x = opt_r.x + 25.0;
                    let lbl_w = (opt_r.w - 25.0 - badge_w - 10.0).max(80.0);
                    d2d.draw_text(
                        opt_label,
                        Rect::new(lbl_x, opt_r.y, lbl_w, opt_r.h),
                        &TextStyle::default()
                            .size(11.2)
                            .medium()
                            .color(Color::white(if selected { 0.98 } else { 0.78 }))
                            .vcenter()
                            .ellipsis(),
                    );

                    let badge_r = Rect::new(
                        opt_r.right() - badge_w - 6.0,
                        opt_r.center_y() - 9.0,
                        badge_w,
                        18.0,
                    );
                    d2d.fill_rounded_rect(
                        badge_r,
                        9.0,
                        Color::white(if *is_neural { 0.11 } else { 0.05 }),
                    );
                    d2d.draw_text(
                        badge,
                        badge_r,
                        &TextStyle::default()
                            .size(9.5)
                            .medium()
                            .color(Color::white(if *is_neural { 0.82 } else { 0.50 }))
                            .center()
                            .vcenter(),
                    );

                    if oh.clicked {
                        voice_mgr.set_voice_preference(opt_id);
                        patch_str(store, ui, "ttsVoice", opt_id);
                        state.voice_dropdown_open = false;
                    }
                }
                y += dd_block_h;
            }

            // Row 3 & Row 4: Whisper STT & Chime
            let extra_rows: [(&str, &str, &str, &str, bool); 2] = [
                (
                    "set_stt_en",
                    "dnSttEnabled",
                    "Local Speech-to-Text (Whisper)",
                    &stt_detail,
                    settings.dn_stt_enabled,
                ),
                (
                    "set_ex_ai",
                    "dnExtrasAi",
                    "AI Completion Chime & Alert",
                    "Play a subtle chime when an AI task or reminder finishes",
                    settings.dn_extras_ai,
                ),
            ];
            for (hit_id, key, lbl, detail, cur) in extra_rows {
                let row_r = Rect::new(inner.x, y, w, 48.0);
                d2d.draw_line(
                    row_r.x + 12.0,
                    row_r.y,
                    row_r.right() - 12.0,
                    row_r.y,
                    1.0,
                    Color::white(0.06),
                );
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    hit_id,
                    row_r,
                    lbl,
                    Some(detail),
                    cur,
                    false,
                    input,
                ) {
                    patch_bool(store, ui, key, v);
                }
                y += 48.0;
            }

            // Row 5: Mic Noise Suppression (Cooling Pad / Fan filter)
            let ns_r = Rect::new(inner.x, y, w, 48.0);
            d2d.draw_line(
                ns_r.x + 12.0,
                ns_r.y,
                ns_r.right() - 12.0,
                ns_r.y,
                1.0,
                Color::white(0.06),
            );
            let ns_seg_w = 180.0_f32;
            let ns_tw = (ns_r.w - ns_seg_w - 32.0).max(90.0);
            d2d.draw_text(
                tr_s("Mic Noise Suppression", "Filter Noise Mic"),
                Rect::new(ns_r.x + 12.0, ns_r.y + 7.0, ns_tw, 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                tr_s(
                    "Filters cooling pad & fan hum during voice",
                    "Saring suara kipas/cooling pad saat voice",
                ),
                Rect::new(ns_r.x + 12.0, ns_r.y + 24.0, ns_tw, 15.0),
                &TextStyle::default()
                    .size(10.2)
                    .color(Color::white(0.44))
                    .vcenter()
                    .ellipsis(),
            );
            if let Some(ns) = draw_segmented(
                d2d,
                hits,
                "set_mic_noise_supp",
                Rect::new(ns_r.right() - ns_seg_w - 12.0, ns_r.center_y() - 13.0, ns_seg_w, 26.0),
                &[
                    ("off", "Off"),
                    ("auto", "Auto"),
                    ("strong", tr_s("Strong", "Kuat")),
                ],
                &settings.mic_noise_suppression,
                None,
                input,
            ) {
                voice_mgr.set_noise_suppression(&ns);
                patch_str(store, ui, "micNoiseSuppression", &ns);
            }
            y += 48.0;

            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            if draw_pill_btn(
                d2d,
                hits,
                "set_test_tts",
                Rect::new(inner.x + 12.0, y + 10.0, 90.0, 24.0),
                "Test Voice",
                false,
                None,
                input,
            ) {
                let vm = Arc::clone(voice_mgr);
                rt.spawn_blocking(move || {
                    let _ = vm.test_speak("Hello! SelaBar voice is ready to help today!");
                });
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_test_mic",
                Rect::new(inner.x + 108.0, y + 10.0, 114.0, 24.0),
                if state.mic_testing { "Recording 5s..." } else { "Test Mic (5s)" },
                state.mic_testing,
                None,
                input,
            ) && !state.mic_testing
            {
                if !whisper::is_available() {
                    state.mic_test_msg =
                        "Whisper model not installed — download CPU or CUDA below."
                            .to_string();
                } else {
                    state.mic_testing = true;
                    state.mic_test_msg = "Listening for 4.5 seconds...".to_string();
                    voice_mgr.run_mic_test(rt, ui.clone());
                }
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_rescan_tts",
                Rect::new(inner.x + 228.0, y + 10.0, 82.0, 24.0),
                tr_s("Scan TTS", "Scan TTS"),
                false,
                None,
                input,
            ) {
                let vm = Arc::clone(voice_mgr);
                let u = ui.clone();
                let dir = state.local_tts_dir_inp.text.trim().to_string();
                rt.spawn_blocking(move || {
                    crate::voice::local_tts::set_custom_tts_dir(&dir);
                    let count = vm.rescan_local_tts();
                    u.send(UiEvent::LocalTtsRescanned {
                        count,
                        message: format!("Ditemukan {} model TTS lokal (Supertonic/Kokoro/Piper).", count),
                    });
                });
            }
            let lt_pick_r = Rect::new(inner.x + 316.0, y + 10.0, 24.0, 24.0);
            d2d.fill_circle(lt_pick_r.center_x(), lt_pick_r.center_y(), 11.5, Color::white(0.065));
            if draw_icon_btn(
                d2d,
                hits,
                "set_voice_lt_pick",
                lt_pick_r,
                IconId::Folder,
                12.0,
                Color::white(0.76),
                Color::white(0.15),
                Some(tr_s("Select custom Local TTS folder", "Pilih folder model TTS lokal")),
                input,
            ) {
                let owner = ui.get_hwnd();
                let u = ui.clone();
                std::thread::spawn(move || {
                    if let Some(dir) = system::pick_folder_dialog(owner, "Pilih Folder Model Local TTS") {
                        u.send(UiEvent::LocalTtsDirPicked(dir));
                    }
                });
            }

            if !has_id_voice
                && draw_pill_btn(
                    d2d,
                    hits,
                    "set_install_id_voice",
                    Rect::new(inner.x + 12.0, y + 40.0, 178.0, 22.0),
                    "Install Offline Voice",
                    false,
                    Some(Color::rgb(251, 191, 36)),
                    input,
                )
            {
                system::open_url_async("ms-settings:regionlanguage");
            }

            if !state.mic_test_msg.is_empty() {
                d2d.draw_text(
                    &state.mic_test_msg,
                    Rect::new(inner.x + 12.0, y + 40.0 + row2_h, w - 24.0, 18.0),
                    &TextStyle::default().size(10.5).color(Color::white(0.75)).ellipsis(),
                );
            }
            if !state.local_tts_msg.is_empty() {
                d2d.draw_text(
                    &state.local_tts_msg,
                    Rect::new(inner.x + 12.0, y + 40.0 + row2_h + msg_h, w - 24.0, 18.0),
                    &TextStyle::default().size(10.2).color(Color::rgb(125, 211, 252)).ellipsis(),
                );
            }
            y += act_h + 14.0;

            y = group_label(d2d, inner.x, y, w, "Download Voice Model (Whisper STT)");
            let dl_active = state.whisper_dl_active || voice_mgr.downloader.is_downloading();
            let has_gpu = downloader::has_nvidia_gpu();
            let has_model = state.whisper_has_model;
            let cpu_installed = state.whisper_cpu_ok;
            let cuda_installed = state.whisper_cuda_ok;
            let dl_msg_h = if !dl_active && !state.whisper_dl_msg.is_empty() {
                20.0
            } else {
                0.0
            };
            let dl_card_h = if dl_active { 66.0 } else { 66.0 + dl_msg_h };
            draw_card_box(d2d, Rect::new(inner.x, y, w, dl_card_h));

            let hint_txt = if let Some(active_lbl) = state.whisper_backend_lbl.as_deref() {
                if has_gpu {
                    format!("Installed: {} • NVIDIA GPU detected", active_lbl)
                } else {
                    format!("Installed: {}", active_lbl)
                }
            } else if has_gpu {
                "NVIDIA GPU detected — CUDA is faster, CPU saves bandwidth".to_string()
            } else {
                "Choose CPU (~190 MB, all PCs) or CUDA (~882 MB, NVIDIA GPU)".to_string()
            };
            d2d.draw_text(
                &hint_txt,
                Rect::new(inner.x + 12.0, y + 7.0, w - 24.0, 16.0),
                &TextStyle::default()
                    .size(10.8)
                    .color(Color::white(0.62))
                    .vcenter()
                    .ellipsis(),
            );

            if dl_active {
                let stage_txt = if state.whisper_dl_stage.is_empty() {
                    "Downloading runtime & voice model...".to_string()
                } else if state.whisper_dl_total_mb > 0.1 {
                    format!(
                        "{}  ({:.1} / {:.1} MB • {}%)",
                        state.whisper_dl_stage,
                        state.whisper_dl_mb,
                        state.whisper_dl_total_mb,
                        (state.whisper_dl_pct * 100.0).round() as u32
                    )
                } else {
                    state.whisper_dl_stage.clone()
                };
                d2d.draw_text(
                    &stage_txt,
                    Rect::new(inner.x + 12.0, y + 27.0, w - 96.0, 16.0),
                    &TextStyle::default()
                        .size(11.0)
                        .medium()
                        .color(Color::white(0.90))
                        .vcenter()
                        .ellipsis(),
                );
                let bar_r = Rect::new(inner.x + 12.0, y + 48.0, w - 98.0, 6.0);
                d2d.fill_rounded_rect(bar_r, 3.0, Color::white(0.10));
                let fill_w = (bar_r.w * state.whisper_dl_pct.clamp(0.03, 1.0)).max(6.0);
                d2d.fill_rounded_rect(
                    Rect::new(bar_r.x, bar_r.y, fill_w, bar_r.h),
                    3.0,
                    Color::rgb(56, 189, 248),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_dl_whisper_cancel",
                    Rect::new(inner.x + w - 76.0, y + 32.0, 64.0, 24.0),
                    "Cancel",
                    false,
                    Some(Color::rgb(248, 113, 113)),
                    input,
                ) {
                    voice_mgr.downloader.cancel();
                    state.whisper_dl_stage = "Cancelling download...".to_string();
                }
            } else {
                let btn_w = (w - 34.0) * 0.5;
                let cpu_lbl = if cpu_installed {
                    "CPU Installed ✓"
                } else if has_model {
                    "Install CPU (~9 MB)"
                } else {
                    "Download CPU (~190 MB)"
                };
                let cuda_lbl = if cuda_installed {
                    "CUDA Installed ✓"
                } else if has_model {
                    "Install CUDA (~701 MB)"
                } else {
                    "Download CUDA (~882 MB)"
                };

                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_dl_whisper_cpu",
                    Rect::new(inner.x + 12.0, y + 29.0, btn_w, 26.0),
                    cpu_lbl,
                    cpu_installed,
                    None,
                    input,
                ) && !cpu_installed
                {
                    state.whisper_dl_active = true;
                    state.whisper_dl_stage = "Preparing CPU download...".to_string();
                    state.whisper_dl_pct = 0.0;
                    state.whisper_dl_mb = 0.0;
                    state.whisper_dl_total_mb = if has_model { 8.8 } else { 190.1 };
                    state.whisper_dl_msg.clear();
                    voice_mgr.downloader.start(WhisperBackendKind::Cpu, rt, ui.clone());
                }

                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_dl_whisper_cuda",
                    Rect::new(inner.x + 12.0 + btn_w + 10.0, y + 29.0, btn_w, 26.0),
                    cuda_lbl,
                    cuda_installed,
                    None,
                    input,
                ) && !cuda_installed
                {
                    state.whisper_dl_active = true;
                    state.whisper_dl_stage = "Preparing CUDA download...".to_string();
                    state.whisper_dl_pct = 0.0;
                    state.whisper_dl_mb = 0.0;
                    state.whisper_dl_total_mb = if has_model { 701.5 } else { 882.8 };
                    state.whisper_dl_msg.clear();
                    voice_mgr.downloader.start(WhisperBackendKind::Cuda, rt, ui.clone());
                }

                if !state.whisper_dl_msg.is_empty() {
                    let is_ok = state.whisper_dl_msg.contains("siap dipakai")
                        || state.whisper_dl_msg.contains("terpasang")
                        || state.whisper_dl_msg.contains("ready")
                        || state.whisper_dl_msg.contains("installed");
                    d2d.draw_text(
                        &state.whisper_dl_msg,
                        Rect::new(inner.x + 12.0, y + 61.0, w - 24.0, 16.0),
                        &TextStyle::default()
                            .size(10.5)
                            .color(if is_ok {
                                Color::rgb(52, 211, 153)
                            } else {
                                Color::rgb(251, 191, 36)
                            })
                            .vcenter()
                            .ellipsis(),
                    );
                }
            }
            y += dl_card_h + 14.0;

            y = group_label(d2d, inner.x, y, w, "Global Hotkeys");

            if let Some(rec_idx) = state.recording_hotkey {
                hits.focused_input = Some("hotkey_capture".to_string());
                for ev in &input.keys {
                    if ev.vk == VK_ESCAPE {
                        state.recording_hotkey = None;
                        state.hotkey_err.clear();
                        hits.focused_input = None;
                        voice_mgr.hotkeys.set_paused(false);
                        break;
                    }
                    if let Some(combo) = hotkey::format_hotkey_key_event(ev.vk, ev.ctrl, ev.alt, ev.shift) {
                        let cur = [
                            settings.hotkey_voice.as_str(),
                            settings.hotkey_dictate.as_str(),
                            settings.hotkey_ask.as_str(),
                            settings.hotkey_chat.as_str(),
                            settings.hotkey_screen_ai.as_str(),
                        ];
                        let dup = cur.iter().enumerate().any(|(j, existing)| {
                            j != rec_idx && existing.eq_ignore_ascii_case(&combo)
                        });
                        if dup {
                            state.hotkey_err = format!("Shortcut {} sudah dipakai aksi lain.", combo);
                        } else {
                            let setting_keys = [
                                "hotkeyVoice",
                                "hotkeyDictate",
                                "hotkeyAsk",
                                "hotkeyChat",
                                "hotkeyScreenAi",
                            ];
                            let mut next = HotkeyBindings::from_settings(settings);
                            match rec_idx {
                                0 => next.voice = combo.clone(),
                                1 => next.dictate = combo.clone(),
                                2 => next.ask = combo.clone(),
                                3 => next.chat = combo.clone(),
                                4 => next.screen_ai = combo.clone(),
                                _ => {}
                            }
                            patch_str(store, ui, setting_keys[rec_idx], &combo);
                            state.recording_hotkey = None;
                            state.hotkey_err.clear();
                            hits.focused_input = None;
                            voice_mgr.hotkeys.reload_bindings(next);
                            voice_mgr.hotkeys.set_paused(false);
                        }
                        break;
                    }
                }
            }

            let err_text = if !state.hotkey_err.is_empty() {
                state.hotkey_err.clone()
            } else if !hotkey_failures.is_empty() {
                format!("Bentrok hotkey: {}", hotkey_failures.join(", "))
            } else {
                String::new()
            };
            let hk_rows: [(&str, &str); 5] = [
                ("Live Voice AI", settings.hotkey_voice.as_str()),
                ("Dictate to Cursor", settings.hotkey_dictate.as_str()),
                ("Ask AI", settings.hotkey_ask.as_str()),
                ("Chat AI", settings.hotkey_chat.as_str()),
                ("Full Screen to AI", settings.hotkey_screen_ai.as_str()),
            ];
            let err_h = if err_text.is_empty() { 0.0 } else { 22.0 };
            let hk_h = hk_rows.len() as f32 * 36.0 + 38.0 + err_h;
            draw_card_box(d2d, Rect::new(inner.x, y, w, hk_h));

            for (idx, (lbl, val)) in hk_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 36.0);
                if idx > 0 {
                    d2d.draw_line(
                        row_r.x + 12.0,
                        row_r.y,
                        row_r.right() - 12.0,
                        row_r.y,
                        1.0,
                        Color::white(0.06),
                    );
                }
                d2d.draw_text(
                    lbl,
                    Rect::new(row_r.x + 12.0, row_r.y, (row_r.w - 160.0).max(80.0), row_r.h),
                    &TextStyle::default()
                        .size(12.0)
                        .medium()
                        .color(Color::white(0.90))
                        .vcenter(),
                );
                let is_rec = state.recording_hotkey == Some(idx);
                let pill_lbl = if is_rec { "Tekan tombol..." } else { *val };
                let pill_r = Rect::new(row_r.right() - 134.0, row_r.y + 6.0, 122.0, 24.0);
                if draw_pill_btn(
                    d2d,
                    hits,
                    &format!("set_hk_{}", idx),
                    pill_r,
                    pill_lbl,
                    is_rec,
                    if is_rec { Some(accent) } else { None },
                    input,
                ) {
                    if is_rec {
                        state.recording_hotkey = None;
                        state.hotkey_err.clear();
                        hits.focused_input = None;
                        voice_mgr.hotkeys.set_paused(false);
                    } else {
                        state.recording_hotkey = Some(idx);
                        state.hotkey_err.clear();
                        hits.focused_input = Some("hotkey_capture".to_string());
                        voice_mgr.hotkeys.set_paused(true);
                    }
                }
                y += 36.0;
            }

            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                tr_s("Click a shortcut then press new keys • Esc: Cancel", "Klik shortcut lalu tekan kombinasi baru • Esc: Batal"),
                Rect::new(inner.x + 12.0, y, (w - 132.0).max(80.0), 38.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.45))
                    .vcenter()
                    .ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_hk_reset",
                Rect::new(inner.x + w - 114.0, y + 7.0, 102.0, 24.0),
                "Reset Default",
                false,
                None,
                input,
            ) {
                let def = HotkeyBindings::default();
                let mut m = Map::new();
                m.insert("hotkeyVoice".to_string(), Value::String(def.voice.clone()));
                m.insert("hotkeyDictate".to_string(), Value::String(def.dictate.clone()));
                m.insert("hotkeyAsk".to_string(), Value::String(def.ask.clone()));
                m.insert("hotkeyChat".to_string(), Value::String(def.chat.clone()));
                m.insert("hotkeyScreenAi".to_string(), Value::String(def.screen_ai.clone()));
                store.patch_settings(Some(ui), m);
                state.recording_hotkey = None;
                state.hotkey_err.clear();
                hits.focused_input = None;
                voice_mgr.hotkeys.reload_bindings(def);
                voice_mgr.hotkeys.set_paused(false);
            }
            y += 38.0;

            if !err_text.is_empty() {
                d2d.draw_text(
                    &err_text,
                    Rect::new(inner.x + 12.0, y, w - 24.0, 18.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(Color::rgb(255, 69, 58))
                        .ellipsis(),
                );
                y += 22.0;
            }
        }

        SettingsSection::Integrations => {
            if !state.ob_ws_requested {
                state.ob_ws_requested = true;
                state.ob_mcp_detected = integrations::read_openbot_mcp_connected(settings.bridge_server_port);
                let st_c = store.clone();
                let u = ui.clone();
                rt.spawn(async move {
                    let info = integrations::probe_openbot(&st_c).await;
                    u.send(UiEvent::OpenBotProbeResult {
                        ok: info.ok,
                        agents: info.agents,
                        message: info.message,
                    });
                });
            }

            let rx = inner.x + 12.0;
            let rw = w - 24.0;
            let eff_port = if settings.bridge_server_port < 1024 {
                19480
            } else {
                settings.bridge_server_port
            };
            let mut sec_val = state.bridge_secret_inp.text.trim().to_string();
            if sec_val.is_empty() {
                sec_val = store.read_bridge_secret(None);
            }
            if sec_val.is_empty() {
                sec_val = crate::backend::bridge_server::generate_bridge_secret();
                let _ = store.write_bridge_secret(Some(ui), &sec_val);
                state.bridge_secret_inp.set_text(&sec_val);
            }

            // 1. Clickable Brand Tiles (OpenBot & Gmail / Google Calendar)
            let ob_online = state.openbot_online == Some(true);
            let bot_cnt = if !state.ob_workspace_agents.is_empty() {
                state.ob_workspace_agents.len()
            } else {
                state.openbot_agents.len()
            };
            let gc_connected = settings.gcal_enabled;

            y = group_label(d2d, inner.x, y, w, "Integrasi Aplikasi (Klik logo untuk mengatur)");
            let tile_gap = 10.0;
            let tile_w = ((w - tile_gap) * 0.5).max(150.0);
            let tile_h = 74.0;
            let ob_tile_r = Rect::new(inner.x, y, tile_w, tile_h);
            let gc_tile_r = Rect::new(inner.x + tile_w + tile_gap, y, tile_w, tile_h);

            let ob_sel = state.selected_integration == Some(IntegrationPanel::OpenBot);
            let gc_sel = state.selected_integration == Some(IntegrationPanel::GoogleCalendar);

            let ob_th = hits.register(
                "set_integ_tile_openbot",
                ob_tile_r,
                CursorKind::Pointer,
                Some("Buka pengaturan OpenBot Desktop & MCP".to_string()),
                input,
            );
            let gc_th = hits.register(
                "set_integ_tile_gcal",
                gc_tile_r,
                CursorKind::Pointer,
                Some("Buka pengaturan Google Calendar & Gmail OAuth".to_string()),
                input,
            );

            let ob_sub = if ob_online && bot_cnt > 0 {
                format!("Terhubung · {} bot", bot_cnt)
            } else if ob_online {
                "Terhubung ✓".to_string()
            } else if settings.openbot_enabled {
                "Aktif · Klik atur".to_string()
            } else {
                "Belum terhubung".to_string()
            };
            let ob_dot = if ob_online {
                Color::rgb(52, 211, 153)
            } else if settings.openbot_enabled {
                Color::rgb(251, 191, 36)
            } else {
                Color::white(0.32)
            };

            let gc_sub = if gc_connected {
                let acct = settings.gcal_account_email.trim();
                if acct.is_empty() {
                    "Terhubung ✓".to_string()
                } else {
                    acct.to_string()
                }
            } else {
                "Gmail · Klik hubungkan".to_string()
            };
            let gc_dot = if gc_connected {
                Color::rgb(52, 211, 153)
            } else {
                Color::white(0.32)
            };

            for (tr_r, sel, hov, icon, title, sub, dot_col) in [
                (
                    ob_tile_r,
                    ob_sel,
                    ob_th.hovered,
                    IconId::LogoOpenBot,
                    "OpenBot",
                    ob_sub,
                    ob_dot,
                ),
                (
                    gc_tile_r,
                    gc_sel,
                    gc_th.hovered,
                    IconId::LogoGmail,
                    "Google Calendar",
                    gc_sub,
                    gc_dot,
                ),
            ] {
                d2d.fill_rounded_rect(
                    tr_r,
                    12.0,
                    if sel {
                        Color::white(0.085)
                    } else if hov {
                        Color::white(0.055)
                    } else {
                        Color::white(0.032)
                    },
                );
                d2d.stroke_rounded_rect(
                    tr_r,
                    12.0,
                    if sel { 1.35 } else { 1.0 },
                    if sel {
                        Color::white(0.36)
                    } else if hov {
                        Color::white(0.16)
                    } else {
                        Color::white(0.07)
                    },
                );

                let badge_r = Rect::new(tr_r.x + 12.0, tr_r.center_y() - 19.0, 38.0, 38.0);
                d2d.fill_rounded_rect(badge_r, 10.0, Color::white(0.065));
                d2d.stroke_rounded_rect(badge_r, 10.0, 1.0, Color::white(0.10));
                d2d.draw_icon(icon, badge_r.inset(8.0, 8.0), Color::white(1.0), 1.8, 1.0);

                let tx = badge_r.right() + 11.0;
                let tw = (tr_r.right() - 28.0 - tx).max(40.0);
                d2d.draw_text(
                    title,
                    Rect::new(tx, tr_r.y + 16.0, tw, 18.0),
                    &TextStyle::default()
                        .size(12.5)
                        .semibold()
                        .color(Color::white(0.95))
                        .vcenter()
                        .ellipsis(),
                );
                d2d.fill_circle(tx + 3.5, tr_r.y + 45.0, 3.2, dot_col);
                d2d.draw_text(
                    &sub,
                    Rect::new(tx + 11.0, tr_r.y + 36.0, (tw - 11.0).max(20.0), 18.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(Color::white(if sel || hov { 0.78 } else { 0.54 }))
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_icon(
                    if sel {
                        IconId::ChevronDown
                    } else {
                        IconId::ChevronRight
                    },
                    Rect::new(tr_r.right() - 22.0, tr_r.center_y() - 6.0, 12.0, 12.0),
                    Color::white(if sel { 0.85 } else { 0.42 }),
                    1.9,
                    1.0,
                );
            }

            if ob_th.clicked {
                state.selected_integration = if ob_sel {
                    None
                } else {
                    Some(IntegrationPanel::OpenBot)
                };
            }
            if gc_th.clicked {
                state.selected_integration = if gc_sel {
                    None
                } else {
                    Some(IntegrationPanel::GoogleCalendar)
                };
            }
            y += tile_h + 12.0;
            if state.selected_integration != state.last_integration {
                state.last_integration = state.selected_integration;
                state.integ_panel_anim = 0.0;
            }
            if state.integ_panel_anim < 1.0 {
                let k = (1.0 - (-15.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
                state.integ_panel_anim += (1.0 - state.integ_panel_anim) * k;
                if (1.0 - state.integ_panel_anim) < 0.004 {
                    state.integ_panel_anim = 1.0;
                }
            }
            let integ_ease = 1.0 - (1.0 - state.integ_panel_anim.clamp(0.0, 1.0)).powi(3);
            if state.selected_integration.is_some() {
                y += (1.0 - integ_ease) * 10.0;
            }

            // 1a. Unified User-Friendly OpenBot & 2-Way MCP Card (expanded on click)
            if state.selected_integration == Some(IntegrationPanel::OpenBot) {
                y = group_label(d2d, inner.x, y, w, "OpenBot Desktop (2-Arah & Bot Aktif)");

            let has_bots = !state.ob_workspace_agents.is_empty() || !state.openbot_agents.is_empty();
            let bots_h = if has_bots { 54.0 } else { 0.0 };
            let show_copy_box = !state.ob_mcp_detected || state.ob_show_mcp_copy;
            let mcp_box_h = if show_copy_box { 108.0 } else { 36.0 };
            let adv_h = if state.ob_show_advanced { 216.0 } else { 0.0 };
            let msg_h = if state.openbot_msg.is_empty() && state.bridge_msg.is_empty() {
                0.0
            } else {
                20.0
            };

            let ob_top = y;
            let ob_h = 88.0 + bots_h + mcp_box_h + 36.0 + adv_h + msg_h;
            draw_card_box(d2d, Rect::new(inner.x, ob_top, w, ob_h));

            // Row 1: Hubungkan OpenBot (otomatis hidupkan server MCP lokal!)
            let row1 = Rect::new(inner.x, y, w - 38.0, 44.0);
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ob_enable",
                row1,
                "Hubungkan OpenBot",
                Some(if ob_online {
                    "Tersambung ✓ (Chat & MCP 2-arah aktif otomatis)"
                } else {
                    "Otomatis aktifkan MCP lokal & baca bot OpenBot"
                }),
                settings.openbot_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "openbotEnabled", v);
                if v && !settings.bridge_server_enabled {
                    patch_bool(store, ui, "bridgeServerEnabled", true);
                }
            }
            let ref_r = Rect::new(inner.x + w - 34.0, y + 11.0, 22.0, 22.0);
            let rh = hits.register(
                "set_ob_refresh",
                ref_r,
                CursorKind::Pointer,
                Some("Cek ulang koneksi OpenBot & MCP".to_string()),
                input,
            );
            d2d.fill_rounded_rect(ref_r, 8.0, Color::white(if rh.hovered { 0.14 } else { 0.07 }));
            d2d.draw_icon(
                IconId::Refresh,
                Rect::new(ref_r.center_x() - 5.5, ref_r.center_y() - 5.5, 11.0, 11.0),
                Color::white(if state.openbot_testing { 0.4 } else { 0.85 }),
                1.8,
                1.0,
            );
            if rh.clicked && !state.openbot_testing {
                state.openbot_testing = true;
                state.openbot_msg = "Memeriksa OpenBot & status MCP...".to_string();
                let st_c = store.clone();
                let u = ui.clone();
                rt.spawn(async move {
                    let info = integrations::probe_openbot(&st_c).await;
                    u.send(UiEvent::OpenBotProbeResult {
                        ok: info.ok,
                        agents: info.agents,
                        message: info.message,
                    });
                });
            }
            y += 44.0;

            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ob_route",
                Rect::new(inner.x, y, w, 40.0),
                "Pakai OpenBot di Ask Mode",
                Some("Jawab pertanyaan Ask Mode lewat bot OpenBot utama (fallback AI SelaBar jika offline)"),
                settings.openbot_route_chat,
                !settings.openbot_enabled,
                input,
            ) {
                patch_bool(store, ui, "openbotRouteChat", v);
            }
            y += 44.0;

            // Connected Bots & Channels showcase with real OpenBot Bloub avatars!
            if has_bots {
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                y += 8.0;
                d2d.draw_text(
                    "Bot & Channel Terdeteksi (klik untuk pilih bot utama Ask)",
                    Rect::new(rx, y, rw, 15.0),
                    &TextStyle::default().size(10.0).color(Color::white(0.50)).ellipsis(),
                );
                y += 18.0;

                let mut bx = rx;
                let bots_snap: Vec<(String, String, String, String)> =
                    if !state.ob_workspace_agents.is_empty() {
                        state
                            .ob_workspace_agents
                            .iter()
                            .map(|a| (a.id.clone(), a.name.clone(), a.avatar_color.clone(), a.avatar_seed.clone()))
                            .collect()
                    } else {
                        state
                            .openbot_agents
                            .iter()
                            .map(|(id, nm)| {
                                (
                                    id.clone(),
                                    nm.clone(),
                                    integrations::resolve_openbot_avatar_hex(id, None, None),
                                    id.clone(),
                                )
                            })
                            .collect()
                    };
                let active_aid = if !state.openbot_agent_inp.text.trim().is_empty() {
                    state.openbot_agent_inp.text.trim().to_string()
                } else {
                    bots_snap.first().map(|b| b.0.clone()).unwrap_or_default()
                };

                for (bi, (aid, aname, acol, aseed)) in bots_snap.iter().take(4).enumerate() {
                    let chip_w = ((aname.len() as f32 * 6.5) + 42.0).clamp(84.0, 146.0);
                    if bx + chip_w > rx + rw {
                        break;
                    }
                    let chip_r = Rect::new(bx, y, chip_w, 24.0);
                    let sel = active_aid == *aid;
                    let bh = hits.register(
                        format!("set_ob_ag_{}", bi),
                        chip_r,
                        CursorKind::Pointer,
                        Some(format!("Pilih {} sebagai bot utama Ask Mode", aname)),
                        input,
                    );
                    d2d.fill_rounded_rect(
                        chip_r,
                        12.0,
                        if sel {
                            Color::from_hex(acol).with_alpha(0.22)
                        } else if bh.hovered {
                            Color::white(0.10)
                        } else {
                            Color::white(0.05)
                        },
                    );
                    d2d.stroke_rounded_rect(
                        chip_r,
                        12.0,
                        1.0,
                        if sel {
                            Color::from_hex(acol).with_alpha(0.72)
                        } else {
                            Color::white(0.10)
                        },
                    );
                    draw_openbot_avatar(
                        d2d,
                        Rect::new(chip_r.x + 7.0, chip_r.center_y() - 5.5, 14.0, 11.0),
                        acol,
                        aseed,
                    );
                    d2d.draw_text(
                        aname,
                        Rect::new(chip_r.x + 25.0, chip_r.y, chip_r.w - 32.0, chip_r.h),
                        &TextStyle::default()
                            .size(10.5)
                            .semibold()
                            .color(Color::white(if sel { 0.98 } else { 0.80 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    if bh.clicked {
                        state.openbot_agent_inp.set_text(aid);
                        patch_str(store, ui, "openbotAgentId", aid);
                    }
                    bx += chip_w + 6.0;
                }

                // Channel pill on right if any
                if let Some(ch) = state.ob_workspace_channels.first() {
                    let ch_lbl = format!("# {}", ch.name);
                    let ch_w = ((ch_lbl.len() as f32 * 6.2) + 34.0).clamp(76.0, 128.0);
                    if bx + ch_w <= rx + rw {
                        let ch_r = Rect::new(bx, y, ch_w, 24.0);
                        d2d.fill_rounded_rect(ch_r, 12.0, Color::white(0.06));
                        d2d.stroke_rounded_rect(ch_r, 12.0, 1.0, Color::white(0.10));
                        let pairs: Vec<(&str, &str)> = bots_snap
                            .iter()
                            .take(2)
                            .map(|b| (b.2.as_str(), b.3.as_str()))
                            .collect();
                        draw_openbot_channel_avatar(
                            d2d,
                            Rect::new(ch_r.x + 6.0, ch_r.center_y() - 6.0, 15.0, 12.0),
                            &pairs,
                        );
                        d2d.draw_text(
                            &ch_lbl,
                            Rect::new(ch_r.x + 24.0, ch_r.y, ch_r.w - 30.0, ch_r.h),
                            &TextStyle::default()
                                .size(10.0)
                                .medium()
                                .color(Color::white(0.78))
                                .vcenter()
                                .ellipsis(),
                        );
                    }
                }
                y += 28.0;
            }

            // Koneksi 2-Arah (OpenBot -> SelaBar via MCP)
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            y += 8.0;
            let mcp_badge_txt = if state.ob_mcp_detected && bridge.is_running() {
                "✓ MCP SelaBar aktif & sudah terpasang di OpenBot"
            } else if bridge.is_running() {
                "MCP SelaBar siap (tempel URL & Header ini di OpenBot)"
            } else {
                "Nyalakan Hubungkan OpenBot di atas untuk menyalakan MCP"
            };
            d2d.draw_text(
                mcp_badge_txt,
                Rect::new(rx, y, rw - 104.0, 20.0),
                &TextStyle::default()
                    .size(10.8)
                    .semibold()
                    .color(if state.ob_mcp_detected && bridge.is_running() {
                        Color::rgb(134, 211, 174)
                    } else {
                        Color::white(0.84)
                    })
                    .vcenter()
                    .ellipsis(),
            );
            if state.ob_mcp_detected
                && draw_pill_btn(
                    d2d,
                    hits,
                    "set_ob_mcp_toggle",
                    Rect::new(rx + rw - 100.0, y, 100.0, 20.0),
                    if state.ob_show_mcp_copy { "Sembunyikan" } else { "Salin Ulang" },
                    false,
                    None,
                    input,
                )
            {
                state.ob_show_mcp_copy = !state.ob_show_mcp_copy;
            }
            y += 28.0;

            if show_copy_box {
                let url_txt = format!("http://127.0.0.1:{}/mcp", eff_port);
                let hdr_preview = "Authorization: Bearer ••••••••••••";
                let hdr_full = format!("Authorization: Bearer {}", sec_val);

                // Row 1: URL MCP + 1-click Copy URL
                let r_url = Rect::new(rx, y, rw, 26.0);
                d2d.fill_rounded_rect(r_url, 7.0, Color::white(0.04));
                d2d.draw_text(
                    "1. URL",
                    Rect::new(r_url.x + 8.0, r_url.y, 58.0, r_url.h),
                    &TextStyle::default().size(10.2).semibold().color(Color::white(0.65)).vcenter(),
                );
                d2d.draw_text(
                    &url_txt,
                    Rect::new(r_url.x + 68.0, r_url.y, r_url.w - 166.0, r_url.h),
                    &TextStyle::default().size(10.5).mono().color(Color::white(0.90)).vcenter().ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_ob_copy_url",
                    Rect::new(r_url.right() - 92.0, r_url.y + 3.0, 88.0, 20.0),
                    "Salin URL",
                    false,
                    None,
                    input,
                ) {
                    if !settings.bridge_server_enabled {
                        patch_bool(store, ui, "bridgeServerEnabled", true);
                    }
                    state.openbot_msg = if clipboard::copy_text(&url_txt) {
                        "URL MCP disalin! Tempel di kolom URL OpenBot -> MCP Servers.".to_string()
                    } else {
                        "Gagal menyalin URL.".to_string()
                    };
                }
                y += 30.0;

                // Row 2: Header Auth + 1-click Copy Header
                let r_hdr = Rect::new(rx, y, rw, 26.0);
                d2d.fill_rounded_rect(r_hdr, 7.0, Color::white(0.04));
                d2d.draw_text(
                    "2. Header",
                    Rect::new(r_hdr.x + 8.0, r_hdr.y, 58.0, r_hdr.h),
                    &TextStyle::default().size(10.2).semibold().color(Color::white(0.65)).vcenter(),
                );
                d2d.draw_text(
                    hdr_preview,
                    Rect::new(r_hdr.x + 68.0, r_hdr.y, r_hdr.w - 166.0, r_hdr.h),
                    &TextStyle::default().size(10.5).mono().color(Color::white(0.75)).vcenter().ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_ob_copy_hdr",
                    Rect::new(r_hdr.right() - 92.0, r_hdr.y + 3.0, 88.0, 20.0),
                    "Salin Header",
                    false,
                    None,
                    input,
                ) {
                    if !settings.bridge_server_enabled {
                        patch_bool(store, ui, "bridgeServerEnabled", true);
                    }
                    state.openbot_msg = if clipboard::copy_text(&hdr_full) {
                        "Header Authorization disalin! Tempel di kolom Header OpenBot.".to_string()
                    } else {
                        "Gagal menyalin Header.".to_string()
                    };
                }
                y += 28.0;
                d2d.draw_text(
                    "OpenBot -> MCP Servers -> HTTP -> tempel URL & Header. (Kirim chat SelaBar -> OpenBot butuh Local Scripts OpenBot)",
                    Rect::new(rx, y, rw, 14.0),
                    &TextStyle::default().size(9.5).color(Color::white(0.42)).ellipsis(),
                );
                y += 14.0;
            }

            // Collapsible Pengaturan Lanjutan (URL, Token, Agent ID, Port, Secret)
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            let adv_r = Rect::new(rx, y + 4.0, rw, 26.0);
            let adv_h = hits.register(
                "set_ob_adv_toggle",
                adv_r,
                CursorKind::Pointer,
                None,
                input,
            );
            d2d.draw_text(
                if state.ob_show_advanced {
                    "▾ Pengaturan Lanjutan (Port, Token & Secret)"
                } else {
                    "▸ Pengaturan Lanjutan (Port, Token & Secret)"
                },
                adv_r,
                &TextStyle::default()
                    .size(10.5)
                    .medium()
                    .color(Color::white(if adv_h.hovered { 0.88 } else { 0.56 }))
                    .vcenter(),
            );
            if adv_h.clicked {
                state.ob_show_advanced = !state.ob_show_advanced;
            }
            y += 32.0;

            if state.ob_show_advanced {
                d2d.draw_text("OpenBot URL", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter());
                state.openbot_url_inp.draw(d2d, hits, "set_ob_url", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "http://127.0.0.1:4800", false, None, input);
                y += 30.0;
                d2d.draw_text("Auth Token", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter());
                state.openbot_token_inp.draw(d2d, hits, "set_ob_tok", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "Kosong = auto-baca OpenBot", true, None, input);
                y += 30.0;
                d2d.draw_text("Agent ID", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter());
                state.openbot_agent_inp.draw(d2d, hits, "set_ob_agent", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "Kosong = otomatis bot pertama", false, None, input);
                y += 30.0;
                d2d.draw_text("Local Port", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter());
                state.bridge_port_inp.draw(d2d, hits, "set_br_port", Rect::new(rx + 100.0, y, 100.0, 25.0), "19480", false, None, input);
                y += 30.0;
                d2d.draw_text("Bridge Secret", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter());
                state.bridge_secret_inp.draw(d2d, hits, "set_br_sec", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "Bearer secret", true, None, input);
                y += 34.0;

                if draw_primary_btn(d2d, hits, "set_ob_save_adv", Rect::new(rx, y, 134.0, 25.0), "Simpan & Restart", input) {
                    let port: u16 = state.bridge_port_inp.text.trim().parse::<u16>().unwrap_or(19480).max(1024);
                    state.bridge_port_inp.set_text(port.to_string());
                    let mut m = Map::new();
                    m.insert("openbotUrl".to_string(), Value::String(state.openbot_url_inp.text.trim().to_string()));
                    m.insert("openbotAgentId".to_string(), Value::String(state.openbot_agent_inp.text.trim().to_string()));
                    m.insert("bridgeServerPort".to_string(), Value::from(port));
                    store.patch_settings(Some(ui), m);
                    let _ = store.write_openbot_token(Some(ui), state.openbot_token_inp.text.trim());
                    let _ = store.write_bridge_secret(Some(ui), state.bridge_secret_inp.text.trim());
                    state.openbot_msg = format!("Pengaturan lanjutan tersimpan (port {}) ✓", port);
                }
                if draw_pill_btn(d2d, hits, "set_br_regen", Rect::new(rx + 142.0, y, 132.0, 24.0), "Buat Secret Baru", false, None, input) {
                    let g = crate::backend::bridge_server::generate_bridge_secret();
                    state.bridge_secret_inp.set_text(&g);
                    let _ = store.write_bridge_secret(Some(ui), &g);
                    state.openbot_msg = "Bridge Secret baru dibuat — salin ulang Header di atas.".to_string();
                }
                y += 32.0;
            }

            let shown_msg = if !state.openbot_msg.is_empty() {
                state.openbot_msg.as_str()
            } else {
                state.bridge_msg.as_str()
            };
            if !shown_msg.is_empty() {
                d2d.draw_text(
                    shown_msg,
                    Rect::new(rx, y, rw, 16.0),
                    &TextStyle::default().size(10.2).color(Color::rgb(125, 211, 252)).ellipsis(),
                );
            }
            y = ob_top + ob_h + 14.0;
            }

            // 1b. Google Calendar (OAuth 2.0 · 2-Arah) (expanded on click)
            if state.selected_integration == Some(IntegrationPanel::GoogleCalendar) {
                y = group_label(d2d, inner.x, y, w, "Google Calendar (OAuth 2.0 · 2-Arah)");
                let gc_top = y;
            let gc_link_h = if !gc_connected && !state.gcal_auth_url.is_empty() {
                36.0
            } else {
                0.0
            };
            let gc_guide_h = if state.gcal_show_guide { 96.0 } else { 0.0 };
            let gc_msg_h = if state.gcal_msg.is_empty() { 0.0 } else { 20.0 };
            let gc_h = 138.0 + gc_link_h + gc_guide_h + gc_msg_h;
            draw_card_box(d2d, Rect::new(inner.x, gc_top, w, gc_h));
            y += 10.0;
            let gc_dot_col = if gc_connected {
                Color::rgb(52, 211, 153)
            } else {
                Color::white(0.32)
            };
            d2d.fill_circle(rx + 6.0, y + 9.0, 3.8, gc_dot_col);
            let gc_status_txt = if gc_connected {
                let acct = if settings.gcal_account_email.trim().is_empty() {
                    "Akun Google terhubung".to_string()
                } else {
                    settings.gcal_account_email.trim().to_string()
                };
                if settings.gcal_last_sync_ms > 0 {
                    format!("{} · Sinkron otomatis 2-arah aktif", acct)
                } else {
                    acct
                }
            } else {
                "Belum terhubung — baca, tambah & hapus event 2-arah".to_string()
            };
            d2d.draw_text(
                &gc_status_txt,
                Rect::new(rx + 16.0, y, rw - 110.0, 18.0),
                &TextStyle::default()
                    .size(11.2)
                    .semibold()
                    .color(if gc_connected {
                        Color::white(0.92)
                    } else {
                        Color::white(0.64)
                    })
                    .vcenter()
                    .ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_gcal_guide_btn",
                Rect::new(rx + rw - 92.0, y - 1.0, 92.0, 20.0),
                if state.gcal_show_guide {
                    "Tutup Panduan"
                } else {
                    "Panduan Setup"
                },
                state.gcal_show_guide,
                None,
                input,
            ) {
                state.gcal_show_guide = !state.gcal_show_guide;
            }
            y += 26.0;

            d2d.draw_text(
                "Client ID",
                Rect::new(rx, y, 88.0, 24.0),
                &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter(),
            );
            state.gcal_client_id_inp.draw(
                d2d,
                hits,
                "set_gcal_cid",
                Rect::new(rx + 92.0, y, rw - 92.0, 25.0),
                "xxxx.apps.googleusercontent.com",
                false,
                None,
                input,
            );
            y += 30.0;

            d2d.draw_text(
                "Client Secret",
                Rect::new(rx, y, 88.0, 24.0),
                &TextStyle::default().size(10.8).color(Color::white(0.70)).vcenter(),
            );
            state.gcal_client_secret_inp.draw(
                d2d,
                hits,
                "set_gcal_csec",
                Rect::new(rx + 92.0, y, rw - 92.0, 25.0),
                "Opsional untuk Desktop App (DPAPI tersimpan aman)",
                true,
                None,
                input,
            );
            y += 32.0;

            if !gc_connected {
                let link_lbl = if state.gcal_busy && !state.gcal_auth_url.is_empty() {
                    "Buat Ulang Link"
                } else {
                    "Generate & Salin Link"
                };
                let mut auto_open_req: Option<bool> = None;
                if draw_primary_btn(
                    d2d,
                    hits,
                    "set_gcal_gen_link",
                    Rect::new(rx, y, 158.0, 25.0),
                    link_lbl,
                    input,
                ) {
                    auto_open_req = Some(false);
                }
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_connect",
                    Rect::new(rx + 166.0, y + 1.0, 118.0, 23.0),
                    "Buka di Browser",
                    false,
                    None,
                    input,
                ) {
                    auto_open_req = Some(true);
                }
                if let Some(auto_open) = auto_open_req {
                    let cid = state.gcal_client_id_inp.text.trim().to_string();
                    let csec = state.gcal_client_secret_inp.text.trim().to_string();
                    if cid.is_empty() {
                        state.gcal_msg = "Masukkan Google OAuth Client ID terlebih dahulu.".to_string();
                    } else {
                        if let Some(prev) = state.gcal_auth_cancel.take() {
                            prev.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                        state.gcal_auth_cancel = Some(Arc::clone(&cancel));
                        state.gcal_busy = true;
                        state.gcal_auth_url.clear();
                        state.gcal_msg = if auto_open {
                            "Membuka login Google di browser...".to_string()
                        } else {
                            "Membuat link login & menyalin ke clipboard...".to_string()
                        };
                        let st_c = store.clone();
                        let ui_c = ui.clone();
                        rt.spawn(async move {
                            gcal::start_oauth_flow(st_c, ui_c, cid, csec, auto_open, cancel).await;
                        });
                    }
                }
            } else {
                let sync_lbl = if state.gcal_busy {
                    "Menyinkronkan..."
                } else {
                    "Sinkron Sekarang"
                };
                if draw_primary_btn(
                    d2d,
                    hits,
                    "set_gcal_sync_now",
                    Rect::new(rx, y, 136.0, 25.0),
                    sync_lbl,
                    input,
                ) && !state.gcal_busy
                {
                    state.gcal_busy = true;
                    state.gcal_msg = "Menyinkronkan Google Calendar...".to_string();
                    let st_c = store.clone();
                    let ui_c = ui.clone();
                    rt.spawn(async move {
                        let _ = gcal::sync_events(&st_c, &ui_c).await;
                    });
                }
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_disconnect",
                    Rect::new(rx + 144.0, y + 1.0, 88.0, 23.0),
                    "Putuskan",
                    false,
                    Some(Color::rgb(248, 113, 113)),
                    input,
                ) && !state.gcal_busy
                {
                    gcal::disconnect(store, ui);
                    state.gcal_msg = "Koneksi Google Calendar diputuskan.".to_string();
                }
            }
            y += 32.0;

            if !gc_connected && !state.gcal_auth_url.is_empty() {
                let link_box = Rect::new(rx, y, rw, 28.0);
                d2d.fill_rounded_rect(link_box, 8.0, Color::white(0.04));
                d2d.stroke_rounded_rect(link_box, 8.0, 1.0, Color::white(0.08));
                d2d.draw_text(
                    &state.gcal_auth_url,
                    Rect::new(link_box.x + 10.0, link_box.y, link_box.w - 134.0, link_box.h),
                    &TextStyle::default()
                        .size(10.0)
                        .mono()
                        .color(Color::white(0.74))
                        .vcenter()
                        .ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_copy_url",
                    Rect::new(link_box.right() - 120.0, link_box.y + 4.0, 56.0, 20.0),
                    "Salin",
                    false,
                    None,
                    input,
                ) && clipboard::copy_text(&state.gcal_auth_url)
                {
                    state.gcal_msg =
                        "Link disalin! Tempel di browser pilihanmu, pilih akun Google, lalu Allow."
                            .to_string();
                }
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_cancel_url",
                    Rect::new(link_box.right() - 60.0, link_box.y + 4.0, 54.0, 20.0),
                    "Batal",
                    false,
                    Some(Color::rgb(248, 113, 113)),
                    input,
                ) {
                    if let Some(c) = state.gcal_auth_cancel.take() {
                        c.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    state.gcal_auth_url.clear();
                    state.gcal_busy = false;
                    state.gcal_msg = "Login Google dibatalkan.".to_string();
                }
                y += 36.0;
            }

            if state.gcal_show_guide {
                let guide_r = Rect::new(rx, y, rw, 88.0);
                d2d.fill_rounded_rect(guide_r, 8.0, Color::white(0.035));
                d2d.stroke_rounded_rect(guide_r, 8.0, 1.0, Color::white(0.07));
                d2d.draw_text(
                    "1. Aktifkan Google Calendar API (APIs & Services -> Library).\n2. Di Google Auth Platform -> Audience: pilih External, lalu tambah emailmu di Test users.\n3. Di Clients -> Create Client -> pilih Desktop app, tempel Client ID & Secret di atas, lalu klik Generate & Salin Link.",
                    Rect::new(guide_r.x + 10.0, guide_r.y + 6.0, guide_r.w - 134.0, guide_r.h - 12.0),
                    &TextStyle::default().size(9.8).color(Color::white(0.68)).line_height(13.5),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_open_console",
                    Rect::new(guide_r.right() - 120.0, guide_r.center_y() - 12.0, 110.0, 24.0),
                    "Google Console",
                    false,
                    None,
                    input,
                ) {
                    system::open_url_async("https://console.cloud.google.com/apis/credentials");
                }
                y += 94.0;
            }

            if !state.gcal_msg.is_empty() {
                d2d.draw_text(
                    &state.gcal_msg,
                    Rect::new(rx, y, rw, 16.0),
                    &TextStyle::default().size(10.2).color(Color::rgb(125, 211, 252)).ellipsis(),
                );
            }
            y = gc_top + gc_h + 14.0;
            }

            // 2. Individual Per-Agent Notch Hooks with Authentic Official Brand Logos
            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                "Notch Hooks AI Agent (Aktifkan Satu Per Satu)",
            );
            let hk_rows: [(AgentHookTarget, &str, IconId, bool, bool); 5] = [
                (
                    AgentHookTarget::Claude,
                    "claude",
                    IconId::LogoClaude,
                    state.hooks_detail.claude,
                    state.hooks_detail.claude_detected,
                ),
                (
                    AgentHookTarget::Codex,
                    "codex",
                    IconId::LogoOpenAi,
                    state.hooks_detail.codex,
                    state.hooks_detail.codex_detected,
                ),
                (
                    AgentHookTarget::OpenCode,
                    "opencode",
                    IconId::LogoOpenCode,
                    state.hooks_detail.opencode,
                    state.hooks_detail.opencode_detected,
                ),
                (
                    AgentHookTarget::Agy,
                    "agy",
                    IconId::LogoAntigravity,
                    state.hooks_detail.agy,
                    state.hooks_detail.agy_detected,
                ),
                (
                    AgentHookTarget::ZCode,
                    "zcode",
                    IconId::LogoZCode,
                    state.hooks_detail.zcode,
                    state.hooks_detail.zcode_detected,
                ),
            ];
            let hk_top = y;
            let hk_msg_h = if state.hooks_msg.is_empty() { 0.0 } else { 22.0 };
            let hk_h = (hk_rows.len() as f32 * 46.0) + hk_msg_h;
            draw_card_box(d2d, Rect::new(inner.x, hk_top, w, hk_h));

            for (i, (target, tid, icon, is_active, is_det)) in hk_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 46.0);
                if i > 0 {
                    d2d.draw_line(row_r.x + 12.0, row_r.y, row_r.right() - 12.0, row_r.y, 1.0, Color::white(0.06));
                }
                let h = hits.register(
                    format!("set_hook_{}", tid),
                    row_r,
                    CursorKind::Pointer,
                    None,
                    input,
                );
                if h.hovered {
                    d2d.fill_rounded_rect(row_r.inset(2.0, 2.0), 8.0, Color::white(0.03));
                }
                let b_r = Rect::new(row_r.x + 12.0, row_r.center_y() - 12.0, 24.0, 24.0);
                d2d.fill_rounded_rect(b_r, 7.0, Color::white(if *is_active { 0.09 } else { 0.05 }));
                d2d.stroke_rounded_rect(b_r, 7.0, 1.0, Color::white(0.09));
                d2d.draw_icon(
                    *icon,
                    b_r.inset(4.5, 4.5),
                    Color::white(if *is_active { 0.94 } else { 0.72 }),
                    1.7,
                    1.0,
                );

                let tx = b_r.right() + 10.0;
                let tw = (row_r.w - 46.0 - 54.0).max(80.0);
                let sub_col = if *is_active
                    && *target == AgentHookTarget::Codex
                    && !state.hooks_detail.codex_trusted
                {
                    Color::rgb(226, 184, 114)
                } else if *is_active {
                    Color::rgb(134, 211, 174)
                } else {
                    Color::white(0.44)
                };
                let sub = if *is_active {
                    if *target == AgentHookTarget::Agy {
                        "Aktif ✓ · Pilihan pertanyaan di Notch (mode Turbo tetap otomatis)"
                    } else if *target == AgentHookTarget::Codex
                        && !state.hooks_detail.codex_trusted
                    {
                        "Terpasang · Buka Codex -> Settings -> Hooks lalu klik Trust agar aktif"
                    } else {
                        "Aktif ✓ · Izin & pilihan pertanyaan muncul di Notch"
                    }
                } else if *is_det {
                    "Terdeteksi di PC — nyalakan jika ingin dipakai di Notch"
                } else {
                    "Belum aktif — nyalakan untuk pasang hook CLI ini"
                };
                d2d.draw_text(
                    target.label(),
                    Rect::new(tx, row_r.y + 6.0, tw, 17.0),
                    &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter().ellipsis(),
                );
                d2d.draw_text(
                    sub,
                    Rect::new(tx, row_r.y + 23.0, tw, 15.0),
                    &TextStyle::default()
                        .size(10.2)
                        .color(sub_col)
                        .vcenter()
                        .ellipsis(),
                );
                let sw_r = Rect::new(row_r.right() - 42.0, row_r.center_y() - 9.0, 30.0, 18.0);
                draw_switch_visual(d2d, hits, &format!("set_hook_{}", tid), sw_r, *is_active, h.hovered, state.hooks_syncing);
                if h.clicked && !state.hooks_syncing {
                    let tgt = *target;
                    let turn_on = !*is_active;
                    state.hooks_syncing = true;
                    state.hooks_msg = if turn_on {
                        format!("Memasang hook {}...", tgt.label())
                    } else {
                        format!("Mematikan hook {}...", tgt.label())
                    };
                    let u = ui.clone();
                    rt.spawn_blocking(move || {
                        let res = if turn_on {
                            install_agent_hook(tgt)
                        } else {
                            uninstall_agent_hook(tgt)
                        };
                        match res {
                            Ok(m) => u.send(UiEvent::AgentHooksSynced { ok: true, message: m }),
                            Err(e) => u.send(UiEvent::AgentHooksSynced { ok: false, message: e }),
                        }
                    });
                }
                y += 46.0;
            }
            if !state.hooks_msg.is_empty() {
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                d2d.draw_text(
                    &state.hooks_msg,
                    Rect::new(rx, y + 3.0, rw, 16.0),
                    &TextStyle::default().size(10.0).color(Color::rgb(125, 211, 252)).ellipsis(),
                );
            }
            y = hk_top + hk_h + 14.0;

            // 3. Compact Minimalist Local Neural TTS Discovery & Optional Folder Path
            y = group_label(d2d, inner.x, y, w, "Local Neural TTS");
            let lt_top = y;
            let local_cnt = voice_mgr
                .voice_infos()
                .iter()
                .filter(|v| v.is_local_neural())
                .count();
            let base_h = 46.0;
            let path_h = if state.local_tts_path_open { 36.0 } else { 0.0 };
            let lt_msg_h = if state.local_tts_msg.is_empty() { 0.0 } else { 18.0 };
            let lt_h = base_h + path_h + lt_msg_h;
            draw_card_box(d2d, Rect::new(inner.x, lt_top, w, lt_h));

            let has_custom_dir = !state.local_tts_dir_inp.text.trim().is_empty();
            let dir_short = std::path::Path::new(state.local_tts_dir_inp.text.trim())
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(state.local_tts_dir_inp.text.trim());
            let lt_sub = if has_custom_dir && !dir_short.is_empty() {
                format!("{} model terdeteksi · {}", local_cnt, dir_short)
            } else {
                format!("{} model terdeteksi (Supertonic / Kokoro / Piper)", local_cnt)
            };
            let btn_scan_r = Rect::new(rx + rw - 60.0, y + 11.0, 60.0, 24.0);
            let btn_path_r = Rect::new(btn_scan_r.x - 30.0, y + 11.0, 24.0, 24.0);
            let lbl_max_w = (btn_path_r.x - rx - 8.0).max(80.0);

            d2d.draw_text(
                "Supertonic-3 / Kokoro / Piper",
                Rect::new(rx, y + 6.0, lbl_max_w, 16.0),
                &TextStyle::default().size(11.8).medium().color(Color::white(0.92)).vcenter().ellipsis(),
            );
            d2d.draw_text(
                &lt_sub,
                Rect::new(rx, y + 23.0, lbl_max_w, 15.0),
                &TextStyle::default().size(10.0).color(Color::white(0.46)).vcenter().ellipsis(),
            );

            d2d.fill_circle(
                btn_path_r.center_x(),
                btn_path_r.center_y(),
                11.5,
                Color::white(if state.local_tts_path_open { 0.16 } else { 0.065 }),
            );
            if draw_icon_btn(
                d2d,
                hits,
                "set_lt_toggle_path",
                btn_path_r,
                IconId::Folder,
                12.0,
                Color::white(if state.local_tts_path_open { 0.96 } else { 0.68 }),
                Color::white(0.15),
                Some(tr_s("Custom TTS folder path", "Atur path folder TTS")),
                input,
            ) {
                state.local_tts_path_open = !state.local_tts_path_open;
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_lt_rescan",
                btn_scan_r,
                "Scan",
                false,
                None,
                input,
            ) {
                let dir = state.local_tts_dir_inp.text.trim().to_string();
                let vm = Arc::clone(voice_mgr);
                let u = ui.clone();
                rt.spawn_blocking(move || {
                    crate::voice::local_tts::set_custom_tts_dir(&dir);
                    let count = vm.rescan_local_tts();
                    u.send(UiEvent::LocalTtsRescanned {
                        count,
                        message: format!("Scan selesai: {} model TTS lokal ditemukan.", count),
                    });
                });
            }
            y += base_h;

            if state.local_tts_path_open {
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                let save_r = Rect::new(rx + rw - 54.0, y + 6.0, 54.0, 24.0);
                let brw_r = Rect::new(save_r.x - 28.0, y + 6.0, 24.0, 24.0);
                let inp_w = (brw_r.x - rx - 6.0).max(80.0);
                let inp_act = state.local_tts_dir_inp.draw(
                    d2d,
                    hits,
                    "set_lt_dir",
                    Rect::new(rx, y + 6.0, inp_w, 24.0),
                    "Path folder tambahan (C:\\...)",
                    false,
                    None,
                    input,
                );
                d2d.fill_circle(brw_r.center_x(), brw_r.center_y(), 11.5, Color::white(0.065));
                if draw_icon_btn(
                    d2d,
                    hits,
                    "set_lt_browse",
                    brw_r,
                    IconId::FolderOpen,
                    12.0,
                    Color::white(0.78),
                    Color::white(0.15),
                    Some(tr_s("Browse folder", "Pilih folder")),
                    input,
                ) {
                    let owner = ui.get_hwnd();
                    let u = ui.clone();
                    std::thread::spawn(move || {
                        if let Some(dir) = system::pick_folder_dialog(owner, "Pilih Folder Model Local TTS") {
                            u.send(UiEvent::LocalTtsDirPicked(dir));
                        }
                    });
                }
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_lt_save",
                    save_r,
                    "Save",
                    false,
                    Some(accent),
                    input,
                ) || inp_act.submitted
                {
                    let dir = state.local_tts_dir_inp.text.trim().to_string();
                    patch_str(store, ui, "localTtsDir", &dir);
                    let vm = Arc::clone(voice_mgr);
                    let u = ui.clone();
                    rt.spawn_blocking(move || {
                        crate::voice::local_tts::set_custom_tts_dir(&dir);
                        let count = vm.rescan_local_tts();
                        u.send(UiEvent::LocalTtsRescanned {
                            count,
                            message: format!("Folder disimpan & scan selesai: {} model lokal.", count),
                        });
                    });
                }
                y += path_h;
            }

            if !state.local_tts_msg.is_empty() {
                d2d.draw_text(
                    &state.local_tts_msg,
                    Rect::new(rx, y, rw, 16.0),
                    &TextStyle::default().size(10.0).color(Color::rgb(125, 211, 252)).ellipsis(),
                );
            }
            y = lt_top + lt_h + 14.0;
        }

        SettingsSection::Layout => {
            y = group_label(d2d, inner.x, y, w, "Tabs");
            let tabs = [
                ("desk", "Focus"),
                ("files", "Files"),
                ("music", "Music"),
                ("cal", "Calendar"),
                ("conversation", "Chat"),
                ("teleprompter", "Teleprompter"),
            ];
            let tabs_h = tabs.len() as f32 * 38.0;
            draw_card_box(d2d, Rect::new(inner.x, y, w, tabs_h));
            for (i, (k, lbl)) in tabs.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 38.0);
                if i > 0 {
                    d2d.draw_line(row_r.x + 12.0, row_r.y, row_r.right() - 12.0, row_r.y, 1.0, Color::white(0.06));
                }
                let is_vis = !settings.hidden_views.iter().any(|h| h == k);
                if let Some(next_vis) = grouped_toggle_row(
                    d2d,
                    hits,
                    &format!("set_tabvis_{}", k),
                    row_r,
                    lbl,
                    None,
                    is_vis,
                    false,
                    input,
                ) {
                    let mut next = settings.hidden_views.clone();
                    if next_vis {
                        next.retain(|h| h != k);
                    } else if !next.iter().any(|h| h == k) {
                        next.push((*k).to_string());
                    }
                    let mut m = Map::new();
                    m.insert("hiddenViews".to_string(), Value::from(next));
                    store.patch_settings(Some(ui), m);
                }
                y += 38.0;
            }
            y += 14.0;
        }

        SettingsSection::General => {
            y = group_label(d2d, inner.x, y, w, "Appearance");
            draw_card_box(d2d, Rect::new(inner.x, y, w, 136.0));
            d2d.draw_text(
                "Style",
                Rect::new(inner.x + 12.0, y, 120.0, 40.0),
                &TextStyle::default().size(12.0).medium().color(Color::white(0.92)).vcenter(),
            );
            if let Some(st_id) = draw_segmented(
                d2d,
                hits,
                "set_style",
                Rect::new(inner.x + w - 154.0, y + 7.0, 142.0, 26.0),
                &[("black", "Default"), ("glass", "Glass")],
                &settings.notch_style,
                None,
                input,
            ) {
                patch_str(store, ui, "notchStyle", &st_id);
                if st_id == "glass" {
                    patch_bool(store, ui, "hideInScreenshots", true);
                }
            }
            y += 40.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_music_glow",
                Rect::new(inner.x, y, w, 48.0),
                "Music glow",
                Some("Ambient glow behind expanded notch while music plays"),
                settings.ambient_video,
                false,
                input,
            ) {
                patch_bool(store, ui, "ambientVideo", v);
            }
            y += 48.0;
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_alb_tint",
                Rect::new(inner.x, y, w, 48.0),
                "Album colours",
                Some("Tint notch accents from active album cover art"),
                settings.album_tint,
                false,
                input,
            ) {
                patch_bool(store, ui, "albumTint", v);
            }
            y += 48.0 + 14.0;

            y = group_label(d2d, inner.x, y, w, "App Updates");
            let upd_info = state.update_info.clone();
            let upd_h = if upd_info.is_some() { 86.0 } else { 54.0 };
            draw_card_box(d2d, Rect::new(inner.x, y, w, upd_h));
            let ux = inner.x + 12.0;
            let uw = w - 24.0;
            let headline = match &upd_info {
                Some(info) => format!(
                    "Update available: v{} (installed v{})",
                    info.version,
                    updater::CURRENT_VERSION
                ),
                None => format!("Installed version: SelaBar v{}", updater::CURRENT_VERSION),
            };
            let subline = if !state.update_status.is_empty() {
                state.update_status.as_str()
            } else if state.update_checking {
                "Checking latest release on GitHub..."
            } else {
                "Connected to github.com/kyyyyraa/SelaBar"
            };
            let btns_w = 290.0;
            let text_w = (uw - btns_w - 8.0).max(100.0);
            let head_r = Rect::new(ux, y + 6.0, text_w, 20.0);
            let head_h = hits.register(
                "set_upd_repo_head",
                head_r,
                CursorKind::Pointer,
                Some("Open SelaBar GitHub repository (github.com/kyyyyraa/SelaBar)".to_string()),
                input,
            );
            d2d.draw_text(
                &headline,
                head_r,
                &TextStyle::default()
                    .size(11.5)
                    .semibold()
                    .color(if upd_info.is_some() {
                        Color::rgb(110, 231, 183)
                    } else if head_h.hovered {
                        Color::rgb(147, 197, 253)
                    } else {
                        Color::white(0.92)
                    })
                    .vcenter()
                    .ellipsis(),
            );
            if head_h.clicked {
                system::open_url_async(updater::REPO_URL);
            }
            d2d.draw_text(
                subline,
                Rect::new(ux, y + 27.0, text_w, 16.0),
                &TextStyle::default()
                    .size(10.0)
                    .color(Color::white(0.52))
                    .vcenter()
                    .ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_upd_tutorial_btn",
                Rect::new(ux + uw - 290.0, y + 14.0, 68.0, 24.0),
                "Tutorial",
                false,
                None,
                input,
            ) {
                state.open_tutorial_requested = true;
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_upd_star_btn",
                Rect::new(ux + uw - 216.0, y + 14.0, 58.0, 24.0),
                "★ Star",
                false,
                None,
                input,
            ) {
                system::open_url_async(updater::REPO_URL);
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_upd_repo_btn",
                Rect::new(ux + uw - 152.0, y + 14.0, 52.0, 24.0),
                "Repo",
                false,
                None,
                input,
            ) {
                system::open_url_async(updater::REPO_URL);
            }
            let chk_label = if state.update_checking {
                "Checking..."
            } else {
                "Check Update"
            };
            if draw_pill_btn(
                d2d,
                hits,
                "set_upd_check",
                Rect::new(ux + uw - 94.0, y + 14.0, 94.0, 24.0),
                chk_label,
                false,
                None,
                input,
            ) && !state.update_checking
                && !state.update_downloading
            {
                state.update_checking = true;
                state.update_status = "Checking latest release on GitHub...".to_string();
                let u = ui.clone();
                rt.spawn(async move {
                    let outcome = updater::check_latest_release().await;
                    u.send(UiEvent::UpdateCheckDone {
                        manual: true,
                        outcome,
                    });
                });
            }
            if let Some(info) = upd_info {
                let dl_lbl = if state.update_downloading {
                    "Downloading..."
                } else {
                    "Download & Install"
                };
                if draw_primary_btn(
                    d2d,
                    hits,
                    "set_upd_install",
                    Rect::new(ux, y + 52.0, 128.0, 25.0),
                    dl_lbl,
                    input,
                ) && !state.update_downloading
                {
                    state.update_downloading = true;
                    state.update_status =
                        format!("Downloading SelaBar v{} from GitHub...", info.version);
                    let u = ui.clone();
                    rt.spawn(async move {
                        let res = updater::download_and_launch_installer(&info).await;
                        let (ok, msg) = match res {
                            Ok(m) => (true, m),
                            Err(e) => (false, e),
                        };
                        u.send(UiEvent::UpdateDownloadDone { ok, msg });
                    });
                }
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_upd_notes",
                    Rect::new(ux + 130.0, y + 52.0, 96.0, 24.0),
                    "Release Notes",
                    false,
                    None,
                    input,
                ) {
                    let target = if updater::is_allowed_github_url(
                        state
                            .update_info
                            .as_ref()
                            .map(|i| i.html_url.as_str())
                            .unwrap_or(""),
                    ) {
                        state
                            .update_info
                            .as_ref()
                            .map(|i| i.html_url.clone())
                            .unwrap_or_else(|| format!("{}/releases/latest", updater::REPO_URL))
                    } else {
                        format!("{}/releases/latest", updater::REPO_URL)
                    };
                    system::open_url_async(&target);
                }
            }
            y += upd_h + 14.0;

            y = group_label(d2d, inner.x, y, w, "System");
            if state.displays.is_empty() {
                state.displays = display::get_displays_info();
            }
            let disp_row_h = 68.0;
            let sys_h = 38.0 + 48.0 * 3.0 + disp_row_h;
            draw_card_box(d2d, Rect::new(inner.x, y, w, sys_h));

            let row0 = Rect::new(inner.x, y, w, 38.0);
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_boot",
                row0,
                "Start with Windows",
                None,
                settings.start_on_boot,
                false,
                input,
            ) {
                patch_bool(store, ui, "startOnBoot", v);
                std::thread::spawn(move || {
                    let _ = system::set_start_on_boot(v);
                });
            }
            y += 38.0;

            let sys_detail_rows = [
                (
                    "set_hide_fs",
                    "hideOnFullscreen",
                    "Hide in fullscreen",
                    "Videos, games and F11",
                    settings.hide_on_fullscreen,
                    false,
                ),
                (
                    "set_hide_cap",
                    "hideInScreenshots",
                    "Hide in screenshots",
                    if settings.notch_style == "glass" {
                        "Always on with Glass"
                    } else {
                        "Also screen recordings and sharing"
                    },
                    settings.notch_style == "glass" || settings.hide_in_screenshots,
                    settings.notch_style == "glass",
                ),
                (
                    "set_tuck_br",
                    "tuckForBrowsers",
                    "Shrink over browsers",
                    "Keeps browser tabs visible",
                    settings.tuck_for_browsers,
                    false,
                ),
            ];
            for (hit_id, key, lbl, detail, cur, dis) in sys_detail_rows {
                let rr = Rect::new(inner.x, y, w, 48.0);
                d2d.draw_line(rr.x + 12.0, rr.y, rr.right() - 12.0, rr.y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    hit_id,
                    rr,
                    lbl,
                    Some(detail),
                    cur,
                    dis,
                    input,
                ) {
                    patch_bool(store, ui, key, v);
                }
                y += 48.0;
            }
            // Always-visible Multi-Display & Follow-Cursor selector row
            d2d.draw_line(inner.x + 12.0, y, inner.x + w - 12.0, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                tr_s("Display", "Layar & Multi-Display"),
                Rect::new(inner.x + 12.0, y + 6.0, 150.0, 22.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(Color::white(0.92))
                    .vcenter(),
            );
            let disp_summary = if state.displays.len() <= 1 {
                if let Some(m0) = state.displays.first() {
                    format!(
                        "{} · {}×{} ({:.0}%)",
                        tr_s("1 screen", "1 layar"),
                        m0.width,
                        m0.height,
                        m0.scale_factor * 100.0
                    )
                } else {
                    tr_s("Primary display", "Layar utama").to_string()
                }
            } else {
                format!(
                    "{} {}",
                    state.displays.len(),
                    tr_s("screens detected", "layar terdeteksi")
                )
            };
            d2d.draw_text(
                &disp_summary,
                Rect::new(inner.x + 160.0, y + 6.0, (w - 196.0).max(60.0), 22.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(Color::white(0.46))
                    .right()
                    .vcenter()
                    .ellipsis(),
            );
            let disp_ref_r = Rect::new(inner.x + w - 32.0, y + 7.0, 20.0, 20.0);
            if draw_icon_btn(
                d2d,
                hits,
                "set_disp_refresh",
                disp_ref_r,
                IconId::Refresh,
                11.5,
                Color::white(0.62),
                Color::white(0.09),
                Some(tr_s("Rescan connected displays", "Deteksi ulang layar terhubung")),
                input,
            ) {
                state.displays = display::get_displays_info();
            }

            let pill_y = y + 34.0;
            let mut dx = inner.x + 12.0;
            let max_dx = inner.x + w - 12.0;

            let draw_disp_pill = |d2d: &mut D2dEngine,
                                  hits: &mut HitRegistry,
                                  id: &str,
                                  rect: Rect,
                                  label: &str,
                                  active: bool,
                                  tip: String|
             -> bool {
                let h = hits.register(id, rect, CursorKind::Pointer, Some(tip), input);
                let bg = if active {
                    accent.with_alpha(if h.hovered { 0.28 } else { 0.20 })
                } else if h.hovered {
                    Color::white(0.11)
                } else {
                    Color::white(0.055)
                };
                let bd = if active {
                    accent.with_alpha(0.50)
                } else {
                    Color::white(0.09)
                };
                let fg = if active {
                    Color::white(0.96)
                } else if h.hovered {
                    Color::white(0.90)
                } else {
                    Color::white(0.68)
                };
                d2d.fill_rounded_rect(rect, 11.5, bg);
                d2d.stroke_rounded_rect(rect, 11.5, 1.0, bd);
                d2d.draw_text(
                    label,
                    rect.inset(6.0, 0.0),
                    &TextStyle::default()
                        .size(10.5)
                        .medium()
                        .color(fg)
                        .center()
                        .vcenter()
                        .ellipsis(),
                );
                h.clicked
            };

            let is_primary_sel = settings.selected_display_id.trim().is_empty()
                || settings.selected_display_id == "primary";
            if draw_disp_pill(
                d2d,
                hits,
                "set_disp_primary",
                Rect::new(dx, pill_y, 68.0, 23.0),
                "Primary",
                is_primary_sel,
                tr_s("Always pin SelaBar to Primary display", "Selalu tampil di layar utama").to_string(),
            ) {
                patch_str(store, ui, "selectedDisplayId", "primary");
                display::sync_notch_window(ui.get_hwnd(), store);
            }
            dx += 74.0;

            let is_cursor_sel = matches!(
                settings.selected_display_id.as_str(),
                "cursor" | "follow" | "all"
            );
            let cur_lbl = tr_s("Follow Cursor", "Ikuti Kursor");
            let cur_w = 96.0;
            if draw_disp_pill(
                d2d,
                hits,
                "set_disp_cursor",
                Rect::new(dx, pill_y, cur_w, 23.0),
                cur_lbl,
                is_cursor_sel,
                tr_s(
                    "Automatically move SelaBar to whichever monitor your cursor is on",
                    "Otomatis pindah ke monitor tempat kursor aktif",
                )
                .to_string(),
            ) {
                patch_str(store, ui, "selectedDisplayId", "cursor");
                display::sync_notch_window(ui.get_hwnd(), store);
            }
            dx += cur_w + 6.0;

            for (i, mon) in state.displays.iter().take(3).enumerate() {
                let mw = 68.0;
                if dx + mw > max_dx {
                    break;
                }
                let lbl = if mon.is_primary {
                    format!("{} {}*", tr_s("Display", "Layar"), i + 1)
                } else {
                    format!("{} {}", tr_s("Display", "Layar"), i + 1)
                };
                let act = settings.selected_display_id == mon.id;
                let tip = format!(
                    "{} · {}×{} · {:.0}%",
                    mon.label,
                    mon.width,
                    mon.height,
                    mon.scale_factor * 100.0
                );
                if draw_disp_pill(
                    d2d,
                    hits,
                    &format!("set_disp_{}", i),
                    Rect::new(dx, pill_y, mw, 23.0),
                    &lbl,
                    act,
                    tip,
                ) {
                    patch_str(store, ui, "selectedDisplayId", &mon.id);
                    display::sync_notch_window(ui.get_hwnd(), store);
                }
                dx += mw + 6.0;
            }
            y += disp_row_h;
            y += 14.0;

            let q_card = Rect::new(inner.x, y, w, 44.0);
            draw_card_box(d2d, q_card);
            d2d.draw_text(
                tr_s("Stop & exit SelaBar", "Hentikan & tutup aplikasi SelaBar"),
                Rect::new(q_card.x + 12.0, q_card.y, w - 130.0, q_card.h),
                &TextStyle::default().size(11.5).color(Color::white(0.75)).vcenter().ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_quit_app",
                Rect::new(q_card.right() - 108.0, q_card.center_y() - 12.0, 96.0, 24.0),
                "Quit App",
                false,
                Some(Color::rgb(239, 68, 68)),
                input,
            ) {
                let h = ui.get_hwnd();
                if h.is_valid() {
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                            h.0 as windows_sys::Win32::Foundation::HWND,
                            0x0010, // WM_CLOSE
                            0,
                            0,
                        );
                    }
                }
            }
            y += 58.0;
        }
    }

    let actual_h = (y - start_y + 16.0).max(scroll_pane.h);
    state.measured_h[s_idx] = actual_h;
    state.scroll.update_bounds(scroll_pane.h, actual_h, input);

    if pushed_sec_op {
        d2d.pop_layer();
    }
    hits.pop_clip();
    d2d.pop_clip_rect();
    state.scroll.draw_v_bar(d2d, scroll_pane, input);
}

fn group_label(d2d: &mut D2dEngine, x: f32, y: f32, w: f32, title: &str) -> f32 {
    d2d.draw_text(
        title,
        Rect::new(x + 2.0, y, w - 4.0, 16.0),
        &TextStyle::default().size(11.0).medium().color(Color::white(0.45)),
    );
    y + 21.0
}

fn draw_card_box(d2d: &mut D2dEngine, rect: Rect) {
    d2d.fill_rounded_rect(rect, 12.0, Color::white(0.036));
    d2d.stroke_rounded_rect(rect, 12.0, 1.0, Color::white(0.07));
}

/// High-contrast monochrome primary CTA pill (calm off-white surface, obsidian text — zero neon glare).
fn draw_primary_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    label: &str,
    input: &UiInput,
) -> bool {
    let h = hits.register(id, rect, CursorKind::Pointer, None, input);
    let r = (rect.h * 0.5).min(12.0);
    d2d.fill_rounded_rect(
        rect,
        r,
        Color::white(if h.hovered { 0.98 } else { 0.88 }),
    );
    d2d.draw_text(
        label,
        rect.inset(8.0, 0.0),
        &TextStyle::default()
            .size(11.0)
            .semibold()
            .color(Color::rgb(11, 12, 16))
            .center()
            .vcenter()
            .ellipsis(),
    );
    h.clicked
}

#[allow(clippy::too_many_arguments)]
fn grouped_toggle_row(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    row_r: Rect,
    label: &str,
    detail: Option<&str>,
    checked: bool,
    disabled: bool,
    input: &UiInput,
) -> Option<bool> {
    let h = hits.register(
        id,
        row_r,
        if disabled { CursorKind::Arrow } else { CursorKind::Pointer },
        None,
        input,
    );
    if h.hovered && !disabled {
        d2d.fill_rounded_rect(row_r.inset(2.0, 2.0), 8.0, Color::white(0.03));
    }

    let tx = row_r.x + 12.0;
    let tw = (row_r.w - 60.0).max(80.0);
    if let Some(sub) = detail {
        d2d.draw_text(
            label,
            Rect::new(tx, row_r.y + 7.0, tw, 17.0),
            &TextStyle::default()
                .size(12.0)
                .medium()
                .color(Color::white(if disabled { 0.45 } else { 0.92 }))
                .vcenter()
                .ellipsis(),
        );
        d2d.draw_text(
            sub,
            Rect::new(tx, row_r.y + 24.0, tw, 15.0),
            &TextStyle::default()
                .size(10.5)
                .color(Color::white(0.42))
                .vcenter()
                .ellipsis(),
        );
    } else {
        d2d.draw_text(
            label,
            Rect::new(tx, row_r.y, tw, row_r.h),
            &TextStyle::default()
                .size(12.0)
                .medium()
                .color(Color::white(if disabled { 0.45 } else { 0.92 }))
                .vcenter()
                .ellipsis(),
        );
    }

    let sw_r = Rect::new(row_r.right() - 42.0, row_r.center_y() - 9.0, 30.0, 18.0);
    draw_switch_visual(d2d, hits, id, sw_r, checked, h.hovered, disabled);

    if h.clicked && !disabled {
        Some(!checked)
    } else {
        None
    }
}

fn build_mesh_card_bgra(is_soul: bool) -> Vec<u8> {
    const W: usize = 320;
    const H: usize = 140;
    const RAD: f32 = 18.0;
    let mut buf = vec![0u8; W * H * 4];

    for yy in 0..H {
        let ny = yy as f32 / (H - 1) as f32;
        for xx in 0..W {
            let nx = xx as f32 / (W - 1) as f32;

            // Smooth anti-aliased rounded corners baked directly so GPU draws with zero offscreen layer overhead
            let px = (xx as f32 + 0.5) - W as f32 * 0.5;
            let py = (yy as f32 + 0.5) - H as f32 * 0.5;
            let bx = W as f32 * 0.5 - RAD;
            let by = H as f32 * 0.5 - RAD;
            let qx = px.abs() - bx;
            let qy = py.abs() - by;
            let dist = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - RAD;
            let cov = (0.75 - dist).clamp(0.0, 1.0);
            if cov <= 0.002 {
                continue;
            }

            // Organic sweeping S-curve wave field inspired directly by Foto 5
            let wave = (ny * 3.8 + nx * 1.4).sin() * 0.22 + (nx * 2.1 - ny * 1.7).cos() * 0.14;
            let mix1 = (nx * 0.72 + ny * 0.36 + wave).clamp(0.0, 1.0);
            let swash = ((1.0 - (nx - (0.62 - 0.18 * (ny * 4.4).sin())).abs() * 2.4).clamp(0.0, 1.0)).powf(1.6);

            // Subtle fine grain noise (deterministic hash)
            let h = (xx.wrapping_mul(374761393) ^ yy.wrapping_mul(668265263)) as u32;
            let grain = ((h.wrapping_mul(1274126177) >> 24) as f32 / 255.0 - 0.5) * 10.0;

            let (r0, g0, b0, r1, g1, b1, rs, gs, bs) = if is_soul {
                // Deep ruby crimson -> warm carmine -> vibrant scarlet swirl
                (112.0f32, 18.0, 36.0, 170.0, 25.0, 50.0, 204.0, 44.0, 66.0)
            } else {
                // Royal cobalt-indigo -> oceanic slate-blue -> calm sky swirl
                (34.0f32, 46.0, 158.0, 50.0, 92.0, 168.0, 70.0, 132.0, 192.0)
            };

            let r = (r0 + (r1 - r0) * mix1 + (rs - r1) * swash * 0.65 + grain).clamp(0.0, 255.0);
            let g = (g0 + (g1 - g0) * mix1 + (gs - g1) * swash * 0.65 + grain).clamp(0.0, 255.0);
            let b = (b0 + (b1 - b0) * mix1 + (bs - b1) * swash * 0.65 + grain).clamp(0.0, 255.0);

            let idx = (yy * W + xx) * 4;
            buf[idx] = (b * cov).round() as u8;
            buf[idx + 1] = (g * cov).round() as u8;
            buf[idx + 2] = (r * cov).round() as u8;
            buf[idx + 3] = (cov * 255.0).round() as u8;
        }
    }
    buf
}

#[allow(clippy::too_many_arguments)]
fn draw_assistant_gradient_card(
    d2d: &mut D2dEngine,
    slot_id: &str,
    rect: Rect,
    is_soul: bool,
    title: &str,
    subtitle: &str,
    date_str: &str,
    badge: Option<&str>,
    selected: bool,
    hovered: bool,
) {
    static SOUL_BUF: OnceLock<Vec<u8>> = OnceLock::new();
    static MEM_BUF: OnceLock<Vec<u8>> = OnceLock::new();

    let pixels = if is_soul {
        SOUL_BUF.get_or_init(|| build_mesh_card_bgra(true))
    } else {
        MEM_BUF.get_or_init(|| build_mesh_card_bgra(false))
    };

    d2d.update_dynamic_bgra(slot_id, 320, 140, 3, pixels);
    d2d.draw_dynamic_slot(slot_id, rect, if selected || hovered { 1.0 } else { 0.86 });

    if selected {
        d2d.stroke_rounded_rect(rect, 18.0, 1.6, Color::white(0.84));
    } else if hovered {
        d2d.stroke_rounded_rect(rect, 18.0, 1.1, Color::white(0.38));
    } else {
        d2d.stroke_rounded_rect(rect, 18.0, 1.0, Color::white(0.12));
    }

    // Bold title top-left
    d2d.draw_text(
        title,
        Rect::new(rect.x + 16.0, rect.y + 14.0, rect.w - 64.0, 28.0),
        &TextStyle::default()
            .size(21.0)
            .bold()
            .color(Color::white(0.98))
            .vcenter(),
    );
    // Optional top-right count badge (e.g. Memory item count)
    if let Some(b_txt) = badge {
        let br = Rect::new(rect.right() - 42.0, rect.y + 16.0, 28.0, 18.0);
        d2d.fill_rounded_rect(br, 9.0, Color::white(0.20));
        d2d.draw_text(
            b_txt,
            br,
            &TextStyle::default()
                .size(10.0)
                .bold()
                .color(Color::white(0.96))
                .center()
                .vcenter(),
        );
    }
    // Subtitle below title ("ACCESS WITH CARE")
    d2d.draw_text(
        subtitle,
        Rect::new(rect.x + 16.0, rect.y + 42.0, rect.w - 32.0, 16.0),
        &TextStyle::default()
            .size(10.0)
            .medium()
            .color(Color::white(0.76))
            .vcenter(),
    );

    // Bottom-left date stamp (MM.DD.YY)
    d2d.draw_text(
        date_str,
        Rect::new(rect.x + 16.0, rect.bottom() - 32.0, 110.0, 18.0),
        &TextStyle::default()
            .size(12.5)
            .mono()
            .medium()
            .color(Color::white(0.84))
            .vcenter(),
    );

    // Bottom-right tinted Heart emblem
    let heart_col = if is_soul {
        Color::rgba(255, 196, 206, 0.85)
    } else {
        Color::rgba(196, 224, 255, 0.85)
    };
    d2d.draw_icon(
        IconId::Heart,
        Rect::new(rect.right() - 34.0, rect.bottom() - 32.0, 18.0, 18.0),
        heart_col,
        1.0,
        1.0,
    );
}

fn draw_highlight_frame(
    d2d: &mut D2dEngine,
    rect: Rect,
    radius: f32,
    state: &SettingsTabState,
    keys: &[&str],
    now_ms: u64,
) {
    if now_ms >= state.search_highlight_until_ms {
        return;
    }
    let Some(ref cur) = state.search_highlight_key else {
        return;
    };
    if !keys.contains(&cur.as_str()) {
        return;
    }
    let rem = state.search_highlight_until_ms.saturating_sub(now_ms) as f32;
    let alpha = (rem / 1_500.0).clamp(0.0, 1.0);
    d2d.fill_rounded_rect(rect, radius, Color::rgba(56, 189, 248, 0.08 * alpha));
    d2d.stroke_rounded_rect(rect, radius, 1.6, Color::rgba(56, 189, 248, 0.72 * alpha));
}

fn pick_photo_bg(hwnd: HwndHandle, ui: &UiSender) {
    let u = ui.clone();
    std::thread::spawn(move || {
        if let Some(data_or_path) = system::photo_pick(hwnd) {
            u.send(UiEvent::PhotoPicked(data_or_path));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_index_covers_all_sections_and_40_plus_items() {
        assert!(SETTINGS_SEARCH_INDEX.len() >= 40);
        for sec in [
            SettingsSection::Notch,
            SettingsSection::Companion,
            SettingsSection::Assistant,
            SettingsSection::Voice,
            SettingsSection::Integrations,
            SettingsSection::Layout,
            SettingsSection::General,
        ] {
            assert!(
                SETTINGS_SEARCH_INDEX.iter().any(|i| i.section == sec),
                "missing search items for section {:?}",
                sec
            );
        }
    }

    #[test]
    fn search_finds_soul_md() {
        let hits = search_settings_index("soul.md");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].key, "soul_md");
        assert_eq!(hits[0].section, SettingsSection::Assistant);
        assert_eq!(hits[0].open_assistant_card, Some(AssistantCard::Soul));
    }

    #[test]
    fn search_finds_dexter() {
        let hits = search_settings_index("dexter");
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|i| i.key == "dexter"));
        assert!(hits.iter().all(|i| i.section == SettingsSection::Assistant));
    }

    #[test]
    fn search_finds_realtime() {
        let hits = search_settings_index("realtime");
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|i| i.key == "realtime_provider" || i.key == "live_voice_engine"));
    }

    #[test]
    fn search_finds_gemini_live() {
        let hits = search_settings_index("gemini live");
        assert!(!hits.is_empty());
        assert!(hits.iter().any(|i| i.key == "realtime_provider"));
    }

    #[test]
    fn search_finds_guide() {
        let hits = search_settings_index("guide");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].key, "ai_control_mode");
    }

    #[test]
    fn search_finds_barge() {
        let hits = search_settings_index("barge");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].key, "realtime_barge_in");
        assert_eq!(hits[0].section, SettingsSection::Voice);
    }

    #[test]
    fn search_finds_dive() {
        let hits = search_settings_index("dive");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].key, "dive_mode");
        assert_eq!(hits[0].section, SettingsSection::Assistant);
    }
}

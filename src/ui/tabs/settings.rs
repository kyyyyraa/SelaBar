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
    draw_action_btn, draw_action_icon_btn, draw_copy_btn, draw_icon_btn, draw_icon_pill_btn,
    draw_mic_spectrum, draw_pill_btn, draw_segmented, draw_switch_visual,
    measure_action_btn_width, measure_icon_pill_btn_width, scale_rect_center, ActionButtonState,
    CursorKind, HitRegistry, ScrollState, TextInputState, TextInputStyle, UiInput, VK_ESCAPE,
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

// Consistent 4 px spacing scale and WCAG AA (>= 4.5:1 on #0B0C10 / card surfaces) text colors.
const PAGE_TITLE_H: f32 = 24.0;
const PAGE_TITLE_GAP: f32 = 16.0;
const GROUP_LABEL_H: f32 = 16.0;
const GROUP_LABEL_GAP: f32 = 8.0;
const GROUP_GAP: f32 = 22.0;
const CARD_PAD_X: f32 = 12.0;
const CARD_RADIUS: f32 = 12.0;
const ROW_H_SINGLE: f32 = 40.0;
const ROW_H_DETAIL: f32 = 52.0;

const TEXT_PRIMARY: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.94 };
const TEXT_SECONDARY: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.74 };
const TEXT_GROUP: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.62 };
const TEXT_MUTED: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.58 };
const TEXT_DISABLED: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.52 };

pub const SETTINGS_SEARCH_INDEX: &[SettingsSearchItem] = &[
    // Notch (8)
    SettingsSearchItem {
        key: "shell_mode",
        section: SettingsSection::Notch,
        path_id: "Notch · Bentuk Bar",
        path_en: "Notch · Bar Shape",
        title_id: "Notch / Dynamic Island",
        title_en: "Notch / Dynamic Island",
        desc_id: "Pilih menempel di tepi atas layar atau kapsul melayang dengan tab bawah.",
        desc_en: "Choose flush top edge notch or floating capsule with bottom tabs.",
        keywords: &["notch", "dynamic island", "island", "kapsul", "bentuk", "shape", "bar", "shell"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "notch_size",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan & Jam",
        path_en: "Notch · Appearance & Clock",
        title_id: "Ukuran Notch",
        title_en: "Notch Size",
        desc_id: "Atur skala notch: Kecil, Normal, atau Besar.",
        desc_en: "Adjust notch scale: Small, Normal, or Large.",
        keywords: &["ukuran", "size", "scale", "skala", "kecil", "besar", "notch"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "time_format",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan & Jam",
        path_en: "Notch · Appearance & Clock",
        title_id: "Format Jam",
        title_en: "Clock Format",
        desc_id: "Pilih format 24 jam (21:30) atau 12 jam (9:30 PM).",
        desc_en: "Choose 24-hour (21:30) or 12-hour (9:30 PM) format.",
        keywords: &["jam", "clock", "time", "format", "24h", "12h", "am", "pm"],
        approx_y_ratio: 0.28,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "two_finger_swipe",
        section: SettingsSection::Notch,
        path_id: "Notch · Tampilan & Jam",
        path_en: "Notch · Appearance & Clock",
        title_id: "Geser 2 Jari Ganti Tab",
        title_en: "2-Finger Tab Swipe",
        desc_id: "Geser dua jari di trackpad untuk berpindah tab notch.",
        desc_en: "Slide two fingers horizontally on trackpad to switch notch tabs.",
        keywords: &["swipe", "gesture", "trackpad", "2 jari", "geser", "two finger", "tab"],
        approx_y_ratio: 0.34,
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
        desc_id: "Pilih maks. 4 kartu aktif: Companion, Now Playing, Tugas, Status, Kuota AI.",
        desc_en: "Pick up to 4 active cards: Companion, Now Playing, Tasks, Status, AI Usage.",
        keywords: &["kartu", "cards", "home", "music", "now playing", "sedang diputar", "tasks", "status", "companion"],
        approx_y_ratio: 0.48,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_usage",
        section: SettingsSection::Notch,
        path_id: "Notch · Kuota AI CLI",
        path_en: "Notch · AI CLI Quota",
        title_id: "Kuota AI CLI",
        title_en: "AI CLI Quota",
        desc_id: "Pantau kuota Gemini/AGY, OpenAI Codex, dan Claude Code otomatis.",
        desc_en: "Monitor Gemini/AGY, OpenAI Codex, and Claude Code quotas automatically.",
        keywords: &["ai usage", "usage", "kuota", "quota", "refresh", "muat ulang", "agy", "antigravity", "codex", "claude", "limit"],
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
        desc_id: "Tampilkan baris lirik menggantikan jam saat musik diputar.",
        desc_en: "Show the active lyric line instead of the clock while music plays.",
        keywords: &["lirik", "lyrics", "closed", "closed notch", "tertutup", "musik", "music"],
        approx_y_ratio: 0.88,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "catch_screenshots",
        section: SettingsSection::Notch,
        path_id: "Notch · Notch Tertutup",
        path_en: "Notch · Closed Notch",
        title_id: "Tangkap Screenshot",
        title_en: "Catch Screenshots",
        desc_id: "Simpan screenshot baru langsung ke rak notch.",
        desc_en: "Save new screenshots directly into the notch shelf.",
        keywords: &["screenshot", "open on screenshot", "tangkapan layar", "capture", "shelf", "ss", "snip"],
        approx_y_ratio: 0.94,
        open_assistant_card: None,
        open_integration: None,
    },
    // Companion (5)
    SettingsSearchItem {
        key: "avatar",
        section: SettingsSection::Companion,
        path_id: "Companion · Karakter & Perilaku",
        path_en: "Companion · Character & Behavior",
        title_id: "Karakter Companion",
        title_en: "Companion Character",
        desc_id: "Pilih karakter animasi atau foto sendiri untuk companion.",
        desc_en: "Choose an animated character or custom photo for the companion.",
        keywords: &["avatar", "character", "companion", "ghost", "karakter", "pet", "foto", "photo", "maskot"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "companion_mode",
        section: SettingsSection::Companion,
        path_id: "Companion · Karakter & Perilaku",
        path_en: "Companion · Character & Behavior",
        title_id: "Mode Companion",
        title_en: "Companion Mode",
        desc_id: "Atur tampilan companion: Jam, Focus, Kalender, atau Tidur.",
        desc_en: "Set companion mode: Time, Focus, Calendar, or Sleep.",
        keywords: &["companion mode", "mode", "behavior", "perilaku", "focus", "fokus", "aktif"],
        approx_y_ratio: 0.16,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "companion_sleeps",
        section: SettingsSection::Companion,
        path_id: "Companion · Karakter & Perilaku",
        path_en: "Companion · Character & Behavior",
        title_id: "Tidur Otomatis Companion",
        title_en: "Companion Auto Sleep",
        desc_id: "Atur kapan companion tidur otomatis: Auto, 22:00+, Diam, atau Mati.",
        desc_en: "Choose when the companion falls asleep: Auto, 22:00+, Idle, or Off.",
        keywords: &["sleep", "auto sleep", "auto", "otomatis", "tidur", "idle", "diam", "night", "malam", "companion"],
        approx_y_ratio: 0.24,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "focus_minutes",
        section: SettingsSection::Companion,
        path_id: "Companion · Karakter & Perilaku",
        path_en: "Companion · Character & Behavior",
        title_id: "Durasi Focus",
        title_en: "Focus Duration",
        desc_id: "Atur durasi sesi Focus bawaan dalam menit.",
        desc_en: "Set default focus session length in minutes.",
        keywords: &["focus", "fokus", "pomodoro", "timer", "menit", "minutes", "duration"],
        approx_y_ratio: 0.32,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "weather",
        section: SettingsSection::Companion,
        path_id: "Companion · Cuaca",
        path_en: "Companion · Weather",
        title_id: "Cuaca & Lokasi Kota",
        title_en: "Weather & City Location",
        desc_id: "Tampilkan suhu di kartu Companion dan kelola daftar kota.",
        desc_en: "Show temperature on the Companion card and manage saved cities.",
        keywords: &["cuaca", "weather", "kota", "city", "lokasi", "location", "suhu"],
        approx_y_ratio: 0.52,
        open_assistant_card: None,
        open_integration: None,
    },
    // Assistant (17)
    SettingsSearchItem {
        key: "soul_md",
        section: SettingsSection::Assistant,
        path_id: "Asisten · SOUL.md",
        path_en: "Assistant · SOUL.md",
        title_id: "SOUL.md (Kepribadian Asisten)",
        title_en: "SOUL.md (Assistant Persona)",
        desc_id: "Sunting instruksi karakter, gaya bahasa, dan aturan asisten.",
        desc_en: "Edit persona instructions, tone, and rules for the assistant.",
        keywords: &["soul", "soul.md", "persona", "kepribadian", "prompt", "system prompt", "karakter"],
        approx_y_ratio: 0.0,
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
        desc_id: "Kelola fakta, preferensi, dan konteks yang diingat asisten.",
        desc_en: "Manage facts, preferences, and context remembered by the assistant.",
        keywords: &["memory", "memori", "ingatan", "fakta", "facts", "preferensi"],
        approx_y_ratio: 0.02,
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
        desc_id: "Direktori kerja bawaan untuk operasi berkas dan perintah asisten.",
        desc_en: "Default working directory for assistant file and command tasks.",
        keywords: &["workspace", "folder", "direktori", "directory", "cwd", "path"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_api_key",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Penyedia AI",
        path_en: "Assistant · AI Provider",
        title_id: "API Key & Penyedia AI",
        title_en: "API Keys & AI Providers",
        desc_id: "Atur API Key dan model untuk Gemini, OpenAI, atau Router lokal.",
        desc_en: "Configure API keys and models for Gemini, OpenAI, or Local Router.",
        keywords: &["api key", "apikey", "key", "provider", "penyedia", "otak ai", "llm", "model", "token"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_gemini",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Penyedia AI",
        path_en: "Assistant · AI Provider",
        title_id: "Google Gemini",
        title_en: "Google Gemini",
        desc_id: "Atur API Key Google AI Studio dan pilihan model Gemini.",
        desc_en: "Configure Google AI Studio API key and Gemini model.",
        keywords: &["gemini", "google", "ai studio", "aizasy", "flash", "pro"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_openai",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Penyedia AI",
        path_en: "Assistant · AI Provider",
        title_id: "OpenAI / Groq / OpenRouter",
        title_en: "OpenAI / Groq / OpenRouter",
        desc_id: "Atur Endpoint URL OpenAI, API Key, dan pilihan model.",
        desc_en: "Configure OpenAI-compatible Endpoint URL, API key, and model.",
        keywords: &["openai", "gpt", "gpt-4o", "groq", "openrouter", "endpoint url", "custom", "sk-"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_router",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Penyedia AI",
        path_en: "Assistant · AI Provider",
        title_id: "Local Router (Ollama / LM Studio)",
        title_en: "Local Router (Ollama / LM Studio)",
        desc_id: "Hubungkan Ollama, LM Studio, atau server router lokal.",
        desc_en: "Connect Ollama, LM Studio, or a local router server.",
        keywords: &["9router", "router", "local router", "router lokal", "router url", "ollama", "lm studio", "local", "lokal", "localhost"],
        approx_y_ratio: 0.22,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_access_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Izin Aksi Asisten (Auto / Manual)",
        title_en: "Action Permission (Auto / Manual)",
        desc_id: "Pilih apakah aksi rutin langsung jalan atau minta izin di setiap langkah.",
        desc_en: "Choose whether routine actions run automatically or ask every time.",
        keywords: &["izin", "izin aksi", "access", "permission", "auto", "otomatis", "manual", "approval", "konfirmasi"],
        approx_y_ratio: 0.56,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dive_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Mode Klik Langsung (Dive)",
        title_en: "Direct Click Mode (Dive)",
        desc_id: "Langsung klik tanpa popup panjang atau balasan suara.",
        desc_en: "Clicks immediately without long popups or spoken replies.",
        keywords: &["dive", "dive mode", "mode dive", "deskdive", "skydive", "freefall", "ala deskdive/freefall", "cursor", "kursor"],
        approx_y_ratio: 0.62,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_control_mode",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Mode Kontrol & Panduan (Guide)",
        title_en: "Control & Guide Mode",
        desc_id: "Lihat mode kontrol aktif: Adaptif dengan panah panduan atau Klik Langsung.",
        desc_en: "View active control mode: Adaptive with guide arrows or Direct Click.",
        keywords: &["mode kontrol", "control mode", "guide", "guide mode", "vision-first", "adaptif", "adaptive", "background", "drive", "dry-run", "overlay", "panduan"],
        approx_y_ratio: 0.54,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_screen_stream",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Tangkap Layar Otomatis",
        title_en: "Automatic Screen Capture",
        desc_id: "Siapkan gambar layar selama tugas berjalan supaya lebih cepat.",
        desc_en: "Keeps the current screen ready during a task so it runs faster.",
        keywords: &["screen capture", "stream layar", "screen stream", "layar", "ring-buffer", "ring buffer", "capture"],
        approx_y_ratio: 0.68,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_private_window",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Mode Privat Layar",
        title_en: "Private Window Mode",
        desc_id: "AI hanya melihat jendela aktif, jendela lain disamarkan.",
        desc_en: "AI only sees the active window, other windows are masked.",
        keywords: &["private window", "mode privat", "masking", "masking window lain", "privasi", "privacy", "sensor"],
        approx_y_ratio: 0.72,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_streaming_actions",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Jalankan Langkah Lebih Cepat",
        title_en: "Start Steps Immediately",
        desc_id: "Mulai langkah pertama sebelum seluruh urutan perintah selesai dibuat.",
        desc_en: "Runs the first step before the full sequence finishes generating.",
        keywords: &["streaming aksi", "streaming aksi per-baris", "streaming actions", "dsl", "line", "sse", "cepat"],
        approx_y_ratio: 0.76,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "ai_fast_decider",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Kontrol Desktop",
        path_en: "Assistant · Desktop Control",
        title_id: "Model Cepat Pemilih Tombol",
        title_en: "Fast Button-Picker Model",
        desc_id: "Model ringan opsional untuk memilih elemen layar lebih cepat.",
        desc_en: "Optional lightweight model for picking screen elements faster.",
        keywords: &["fast decider", "decider", "flash-lite", "tier 2", "model ringan", "pemilih tombol"],
        approx_y_ratio: 0.80,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Dexter-1 0.8B (Penunjuk Layar)",
        title_en: "Dexter-1 0.8B (Screen Pointer)",
        desc_id: "Model lokal untuk menunjuk tombol layar secara akurat di PC ini.",
        desc_en: "Local model for accurate on-screen clicking on this PC.",
        keywords: &["dexter", "dexter-1", "0.8b", "pointer", "penunjuk", "grounding", "visual", "download"],
        approx_y_ratio: 0.90,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter_gpu",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Kesiapan Kartu Grafis (GPU)",
        title_en: "GPU Readiness for Dexter",
        desc_id: "Periksa kartu grafis dan memori GPU untuk menjalankan Dexter lokal.",
        desc_en: "Check graphics card and GPU memory for running local Dexter.",
        keywords: &["gpu", "vram", "cuda", "dxgi", "adapter", "nvidia", "rtx", "hardware", "dexter"],
        approx_y_ratio: 0.91,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "dexter_remote",
        section: SettingsSection::Assistant,
        path_id: "Asisten · Dexter-1 0.8B",
        path_en: "Assistant · Dexter-1 0.8B",
        title_id: "Remote Server Dexter",
        title_en: "Remote Dexter Server",
        desc_id: "Hubungkan Dexter-1 ke server GPU lain lewat Server URL WebSocket.",
        desc_en: "Connect Dexter-1 to another GPU server via WebSocket Server URL.",
        keywords: &["runpod", "lan", "remote", "remote server", "server jarak jauh", "server url", "start server", "stop server", "websocket", "ws", "dexter server", "url"],
        approx_y_ratio: 0.96,
        open_assistant_card: None,
        open_integration: None,
    },
    // Voice (13)
    SettingsSearchItem {
        key: "live_voice_engine",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Mode Percakapan Suara",
        title_en: "Voice Conversation Mode",
        desc_id: "Pilih pemrosesan lokal di PC atau suara langsung lewat Live API.",
        desc_en: "Choose local PC processing or direct live audio via Live API.",
        keywords: &["live voice", "realtime", "duplex", "realtime duplex", "engine", "mesin suara", "voice engine", "live api", "percakapan"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_barge_in",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Potong Suara Saat Bicara",
        title_en: "Interrupt When You Speak",
        desc_id: "Menghentikan suara asisten begitu kamu mulai berbicara.",
        desc_en: "Stops the assistant mid-sentence as soon as you start talking.",
        keywords: &["barge-in", "barge", "potong", "potong suara", "interrupt", "sela", "vad"],
        approx_y_ratio: 0.06,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_provider",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Gemini Live / OpenAI Realtime",
        title_en: "Gemini Live / OpenAI Realtime",
        desc_id: "Pilih layanan percakapan suara langsung berjeda rendah.",
        desc_en: "Choose your low-latency live audio provider.",
        keywords: &["gemini live", "openai realtime", "realtime", "duplex", "realtime duplex", "provider", "native audio"],
        approx_y_ratio: 0.10,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_model",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Model Suara Langsung",
        title_en: "Live Audio Model",
        desc_id: "Pilih model audio untuk Gemini Live atau OpenAI Realtime.",
        desc_en: "Choose the audio model for Gemini Live or OpenAI Realtime.",
        keywords: &["realtime model", "aoede", "gpt-4o-realtime", "native audio", "gemini live"],
        approx_y_ratio: 0.14,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_use_router_executor",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Jalankan Aksi Lewat AI Utama (Hybrid)",
        title_en: "Run Actions via Main AI (Hybrid)",
        desc_id: "Live API hanya untuk suara; perintah desktop dijalankan AI utama SelaBar.",
        desc_en: "Live API only handles speech; desktop actions run via your main AI.",
        keywords: &["hybrid", "router", "executor", "gemini live", "stt", "tts", "kuota", "quota"],
        approx_y_ratio: 0.18,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "realtime_send_screen",
        section: SettingsSection::Voice,
        path_id: "Suara · Percakapan",
        path_en: "Voice · Conversation",
        title_id: "Kirim Tampilan Layar Berkala",
        title_en: "Share Screen Periodically",
        desc_id: "Kirim gambar layar otomatis saat mode aksi AI utama dimatikan.",
        desc_en: "Automatically shares screen snapshots when main AI action mode is off.",
        keywords: &["frame layar", "1 fps", "send screen", "realtime screen", "gemini live"],
        approx_y_ratio: 0.20,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "tts_enabled",
        section: SettingsSection::Voice,
        path_id: "Suara · Suara Balasan",
        path_en: "Voice · Voice Replies",
        title_id: "Balasan Suara",
        title_en: "Spoken Replies",
        desc_id: "Bacakan jawaban asisten memakai suara online atau offline.",
        desc_en: "Read assistant replies aloud using online or offline voices.",
        keywords: &["tts", "voice replies", "balasan suara", "text to speech", "speaker", "gadis", "edge"],
        approx_y_ratio: 0.24,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "primary_voice",
        section: SettingsSection::Voice,
        path_id: "Suara · Suara Balasan",
        path_en: "Voice · Voice Replies",
        title_id: "Suara Utama",
        title_en: "Primary Voice",
        desc_id: "Pilih suara utama untuk membacakan balasan asisten.",
        desc_en: "Pick the primary voice used to read assistant replies.",
        keywords: &["suara utama", "primary voice", "voice", "neural", "gadis"],
        approx_y_ratio: 0.30,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "local_tts",
        section: SettingsSection::Voice,
        path_id: "Suara · Suara Balasan",
        path_en: "Voice · Voice Replies",
        title_id: "Model Suara Lokal (Supertonic / Kokoro / Piper)",
        title_en: "Local Voice Models (Supertonic / Kokoro / Piper)",
        desc_id: "Scan dan pilih folder model suara offline lokal.",
        desc_en: "Scan and choose a folder for local offline voice models.",
        keywords: &["local neural tts", "local tts", "tts lokal", "scan", "pindai", "scan tts", "test voice", "tes suara", "browse", "folder tts", "supertonic", "kokoro", "piper"],
        approx_y_ratio: 0.36,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "noise_suppression",
        section: SettingsSection::Voice,
        path_id: "Suara · Mikrofon",
        path_en: "Voice · Microphone",
        title_id: "Filter Bising Mikrofon",
        title_en: "Microphone Noise Filter",
        desc_id: "Redam suara kipas dan kebisingan latar saat merekam.",
        desc_en: "Reduce fan and background noise while speaking.",
        keywords: &["noise suppression", "noise", "bising", "mic", "mikrofon", "redam", "filter"],
        approx_y_ratio: 0.56,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "mic_test",
        section: SettingsSection::Voice,
        path_id: "Suara · Mikrofon",
        path_en: "Voice · Microphone",
        title_id: "Test Mic",
        title_en: "Test Mic",
        desc_id: "Rekam 5 detik untuk menguji mikrofon dan pengenalan suara.",
        desc_en: "Record 5 seconds to test your microphone and speech input.",
        keywords: &["test mic", "tes mic", "tes mikrofon", "mic test", "mikrofon", "microphone", "rekam"],
        approx_y_ratio: 0.62,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "whisper",
        section: SettingsSection::Voice,
        path_id: "Suara · Model Suara",
        path_en: "Voice · Speech Model",
        title_id: "Pengenalan Suara Offline (Whisper)",
        title_en: "Offline Speech Recognition (Whisper)",
        desc_id: "Aktifkan dan download model Whisper lokal untuk pengenalan suara offline.",
        desc_en: "Enable and download local Whisper models for offline speech input.",
        keywords: &["whisper", "stt", "speech to text", "transkripsi", "cpu", "cuda", "download", "unduh", "install", "pasang"],
        approx_y_ratio: 0.72,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "hotkeys",
        section: SettingsSection::Voice,
        path_id: "Suara · Global Shortcuts",
        path_en: "Voice · Global Shortcuts",
        title_id: "Global Shortcuts",
        title_en: "Global Shortcuts",
        desc_id: "Ubah pintasan keyboard untuk Live Voice, Dictate to Cursor, Ask AI, Chat AI, dan Layar AI.",
        desc_en: "Customize keyboard shortcuts for Live Voice, Dictate to Cursor, Ask AI, Chat AI, and Screen AI.",
        keywords: &["hotkey", "hotkeys", "shortcut", "global shortcuts", "pintasan", "pintasan global", "keyboard", "ctrl+alt", "dictate to cursor", "dikte", "live voice", "ask ai", "chat ai", "reset", "screen ai"],
        approx_y_ratio: 0.88,
        open_assistant_card: None,
        open_integration: None,
    },
    // Integrations (4)
    SettingsSearchItem {
        key: "openbot",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Aplikasi Terhubung",
        path_en: "Integrations · Connected Apps",
        title_id: "OpenBot",
        title_en: "OpenBot",
        desc_id: "Hubungkan workspace agen OpenBot, token, dan routing obrolan.",
        desc_en: "Connect OpenBot agent workspace, token, and chat routing.",
        keywords: &["openbot", "bot", "agent", "mcp", "workspace", "channel"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: Some(IntegrationPanel::OpenBot),
    },
    SettingsSearchItem {
        key: "google_calendar",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Aplikasi Terhubung",
        path_en: "Integrations · Connected Apps",
        title_id: "Google Calendar",
        title_en: "Google Calendar",
        desc_id: "Sinkronkan jadwal Google Calendar dengan akun Google kamu.",
        desc_en: "Sync Google Calendar events with your Google account.",
        keywords: &["google calendar", "calendar", "kalender", "gcal", "jadwal", "oauth", "sync now", "setup guide", "disconnect"],
        approx_y_ratio: 0.05,
        open_assistant_card: None,
        open_integration: Some(IntegrationPanel::GoogleCalendar),
    },
    SettingsSearchItem {
        key: "agent_hooks",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · Hook Agen",
        path_en: "Integrations · Agent Hooks",
        title_id: "Hook Agen Coding (Claude / Codex / OpenCode)",
        title_en: "Coding Agent Hooks (Claude / Codex / OpenCode)",
        desc_id: "Tampilkan izin dan pertanyaan dari agen coding langsung di Notch.",
        desc_en: "Show permission and question prompts from coding agents in the Notch.",
        keywords: &["agent hooks", "hooks", "hook", "claude code", "codex", "opencode", "agy", "zcode", "approval"],
        approx_y_ratio: 0.45,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "bridge_server",
        section: SettingsSection::Integrations,
        path_id: "Integrasi · OpenBot",
        path_en: "Integrations · OpenBot",
        title_id: "Server Bridge Lokal (MCP / HTTP)",
        title_en: "Local Bridge Server (MCP / HTTP)",
        desc_id: "Atur port dan kunci rahasia server bridge lokal untuk OpenBot.",
        desc_en: "Configure local bridge server port and secret key for OpenBot.",
        keywords: &["bridge server", "bridge", "port", "secret", "mcp", "server", "19480"],
        approx_y_ratio: 0.20,
        open_assistant_card: None,
        open_integration: Some(IntegrationPanel::OpenBot),
    },
    // Layout (1)
    SettingsSearchItem {
        key: "layout_tabs",
        section: SettingsSection::Layout,
        path_id: "Tata Letak · Tab",
        path_en: "Layout · Tabs",
        title_id: "Tab yang Ditampilkan",
        title_en: "Visible Tabs",
        desc_id: "Pilih tab aktif di notch: Focus, Berkas, Musik, Kalender, Chat, Teleprompter.",
        desc_en: "Choose visible notch tabs: Focus, Files, Music, Calendar, Chat, Teleprompter.",
        keywords: &["tab", "tabs", "layout", "tata letak", "focus", "fokus", "files", "berkas", "music", "musik", "calendar", "kalender", "chat", "chat ai", "obrolan", "teleprompter"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    // General (6)
    SettingsSearchItem {
        key: "ui_language",
        section: SettingsSection::General,
        path_id: "Umum · Bahasa",
        path_en: "General · Language",
        title_id: "Bahasa Antarmuka",
        title_en: "Interface Language",
        desc_id: "Ganti bahasa aplikasi antara English dan Indonesia.",
        desc_en: "Switch app language between English and Indonesian.",
        keywords: &["bahasa", "language", "indonesia", "english", "id", "en", "ui"],
        approx_y_ratio: 0.0,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "appearance_style",
        section: SettingsSection::General,
        path_id: "Umum · Tampilan",
        path_en: "General · Appearance",
        title_id: "Style & Music Glow",
        title_en: "Style & Music Glow",
        desc_id: "Atur Style notch (Solid / Glass), Music Glow, dan warna sampul album.",
        desc_en: "Configure notch Style (Solid / Glass), Music Glow, and album cover tint.",
        keywords: &["style", "gaya", "glass", "solid", "music glow", "cahaya musik", "album", "tampilan", "appearance"],
        approx_y_ratio: 0.16,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "update",
        section: SettingsSection::General,
        path_id: "Umum · Pembaruan",
        path_en: "General · Updates",
        title_id: "Pembaruan Aplikasi",
        title_en: "App Updates",
        desc_id: "Periksa versi terbaru SelaBar di GitHub dan pasang pembaruan.",
        desc_en: "Check GitHub for the latest SelaBar release and install updates.",
        keywords: &["update", "check update", "cek pembaruan", "pembaruan", "release notes", "tutorial", "star", "repository", "versi", "version", "github", "upgrade", "rilis"],
        approx_y_ratio: 0.34,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "start_on_boot",
        section: SettingsSection::General,
        path_id: "Umum · Sistem",
        path_en: "General · System",
        title_id: "Jalankan saat Windows dimulai",
        title_en: "Start with Windows",
        desc_id: "Buka SelaBar otomatis ketika login ke Windows.",
        desc_en: "Launch SelaBar automatically when signing in to Windows.",
        keywords: &["auto start", "autostart", "startup", "boot", "start with windows", "windows", "mulai otomatis"],
        approx_y_ratio: 0.50,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "hide_visibility",
        section: SettingsSection::General,
        path_id: "Umum · Sistem",
        path_en: "General · System",
        title_id: "Layar Penuh, Browser & Tangkapan Layar",
        title_en: "Fullscreen, Browsers & Screenshots",
        desc_id: "Atur sembunyi otomatis saat layar penuh, browser, atau screenshot.",
        desc_en: "Configure auto-hide for fullscreen, browsers, or screenshots.",
        keywords: &["fullscreen", "hide in fullscreen", "tuck", "browser", "hide in screenshots", "dnd", "do not disturb"],
        approx_y_ratio: 0.58,
        open_assistant_card: None,
        open_integration: None,
    },
    SettingsSearchItem {
        key: "display",
        section: SettingsSection::General,
        path_id: "Umum · Sistem",
        path_en: "General · System",
        title_id: "Display",
        title_en: "Display",
        desc_id: "Pilih layar tempat notch tampil atau ikuti posisi kursor.",
        desc_en: "Choose which monitor hosts the notch or follow the cursor.",
        keywords: &["display", "monitor", "layar", "layar & monitor", "screen", "multi-display", "primary", "cursor", "kursor"],
        approx_y_ratio: 0.72,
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
    /// Read from disk when the General section is first drawn.
    pub backups: Option<Vec<crate::backend::store::BackupInfo>>,
    pub backup_armed: Option<std::path::PathBuf>,
    pub backup_msg: String,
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
    pub mic_test_started_ms: u64,
    pub mic_test_rms: [f32; 5],
    pub mic_test_raw_rms: [f32; 5],
    pub mic_test_finished_ms: u64,
    pub voice_test_speaking: bool,
    pub act_ai_usage_refresh: ActionButtonState,
    pub act_soul_reload: ActionButtonState,
    pub act_ai_save_test: ActionButtonState,
    pub act_dexter_refresh: ActionButtonState,
    pub act_dexter_probe: ActionButtonState,
    pub act_dexter_start_stop: ActionButtonState,
    pub act_local_tts_scan: ActionButtonState,
    pub act_openbot_refresh: ActionButtonState,
    pub act_gcal_connect: ActionButtonState,
    pub act_gcal_sync: ActionButtonState,
    pub act_update_check: ActionButtonState,
    pub act_disp_rescan: ActionButtonState,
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
            backups: None,
            backup_armed: None,
            backup_msg: String::new(),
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
            mic_test_started_ms: 0,
            mic_test_rms: [0.0; 5],
            mic_test_raw_rms: [0.0; 5],
            mic_test_finished_ms: 0,
            voice_test_speaking: false,
            act_ai_usage_refresh: ActionButtonState::default(),
            act_soul_reload: ActionButtonState::default(),
            act_ai_save_test: ActionButtonState::default(),
            act_dexter_refresh: ActionButtonState::default(),
            act_dexter_probe: ActionButtonState::default(),
            act_dexter_start_stop: ActionButtonState::default(),
            act_local_tts_scan: ActionButtonState::default(),
            act_openbot_refresh: ActionButtonState::default(),
            act_gcal_connect: ActionButtonState::default(),
            act_gcal_sync: ActionButtonState::default(),
            act_update_check: ActionButtonState::default(),
            act_disp_rescan: ActionButtonState::default(),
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
    pub fn is_animating(&self, now_ms: u64) -> bool {
        self.nav_indicator_vel.abs() > 0.5
            || self.section_anim < 0.995
            || self.asst_panel_anim < 0.995
            || self.integ_panel_anim < 0.995
            || self.mic_testing
            || (self.mic_test_finished_ms > 0
                && now_ms.saturating_sub(self.mic_test_finished_ms)
                    < crate::ui::widgets::ACTION_RESULT_FADE_MS)
            || self.voice_test_speaking
            || self.act_ai_usage_refresh.is_animating(now_ms)
            || self.act_soul_reload.is_animating(now_ms)
            || self.act_ai_save_test.is_animating(now_ms)
            || self.act_dexter_refresh.is_animating(now_ms)
            || self.act_dexter_probe.is_animating(now_ms)
            || self.act_dexter_start_stop.is_animating(now_ms)
            || self.act_local_tts_scan.is_animating(now_ms)
            || self.act_openbot_refresh.is_animating(now_ms)
            || self.act_gcal_connect.is_animating(now_ms)
            || self.act_gcal_sync.is_animating(now_ms)
            || self.act_update_check.is_animating(now_ms)
            || self.act_disp_rescan.is_animating(now_ms)
    }

    /// Ticks all shared async action buttons, handles minimum spinner hold & timeout auto-recovery,
    /// and smooths live Test Mic RMS bars.
    pub fn tick_actions(&mut self, now_ms: u64, dt: f32, is_id: bool) {
        let timeout_msg = if is_id {
            "Proses melebihi batas waktu. Coba lagi."
        } else {
            "Request timed out. Please try again."
        };
        if let Some((false, r)) = self.act_ai_usage_refresh.tick(now_ms) {
            let _ = r;
        }
        if let Some((false, r)) = self.act_soul_reload.tick(now_ms) {
            if r == "Timed out" {
                self.soul_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_ai_save_test.tick(now_ms) {
            self.ai_testing = false;
            if r == "Timed out" {
                self.router_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_dexter_refresh.tick(now_ms) {
            if r == "Timed out" {
                self.dexter_probe_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_dexter_probe.tick(now_ms) {
            if r == "Timed out" {
                self.dexter_probe_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_dexter_start_stop.tick(now_ms) {
            if r == "Timed out" {
                self.dexter_status.server_starting = false;
                self.dexter_probe_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_local_tts_scan.tick(now_ms) {
            if r == "Timed out" {
                self.local_tts_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_openbot_refresh.tick(now_ms) {
            self.openbot_testing = false;
            if r == "Timed out" {
                self.openbot_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_gcal_connect.tick(now_ms) {
            self.gcal_busy = false;
            if r == "Timed out" {
                self.gcal_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_gcal_sync.tick(now_ms) {
            self.gcal_busy = false;
            if r == "Timed out" {
                self.gcal_msg = timeout_msg.to_string();
            }
        }
        if let Some((false, r)) = self.act_update_check.tick(now_ms) {
            self.update_checking = false;
            if r == "Timed out" {
                self.update_status = timeout_msg.to_string();
            }
        }
        let _ = self.act_disp_rescan.tick(now_ms);

        // Test Mic safety timeout (25s) and smooth real-RMS bar interpolation
        if self.mic_testing {
            if self.mic_test_started_ms > 0
                && now_ms.saturating_sub(self.mic_test_started_ms) >= 25_000
            {
                self.mic_testing = false;
                self.mic_test_finished_ms = now_ms;
                self.mic_test_rms = [0.0; 5];
                self.mic_test_raw_rms = [0.0; 5];
                self.mic_test_msg = timeout_msg.to_string();
            } else {
                let k_up = (1.0 - (-28.0 * dt.clamp(0.001, 0.05)).exp()).clamp(0.18, 1.0);
                let k_dn = (1.0 - (-12.0 * dt.clamp(0.001, 0.05)).exp()).clamp(0.10, 1.0);
                for i in 0..5 {
                    let target = self.mic_test_raw_rms[i].clamp(0.0, 1.0);
                    let k = if target > self.mic_test_rms[i] { k_up } else { k_dn };
                    self.mic_test_rms[i] += (target - self.mic_test_rms[i]) * k;
                    if self.mic_test_rms[i] < 0.005 {
                        self.mic_test_rms[i] = 0.0;
                    }
                }
            }
        } else {
            self.mic_test_rms = [0.0; 5];
            self.mic_test_raw_rms = [0.0; 5];
        }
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
    } else {
        // Draw vertical divider only in embedded notch mode where sidebar has no card border.
        d2d.draw_line(
            side.right() + 9.0,
            area.y + 6.0,
            side.right() + 9.0,
            area.bottom() - 6.0,
            1.0,
            Color::white(0.06),
        );
    }

    let is_id = settings.is_id();
    let tr_s = |en: &'static str, id: &'static str| crate::state::tr(is_id, en, id);
    state.tick_actions(input.now_ms, input.dt, is_id);
    state.voice_test_speaking = voice_mgr.is_speaking();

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
        pad_left: if standalone { 29.0 } else { 25.0 },
        pad_right: if has_search_q { 24.0 } else { 8.0 },
    };
    let search_placeholder = if standalone {
        tr_s("Search settings...", "Cari pengaturan...")
    } else {
        tr_s("Search...", "Cari...")
    };
    let search_act = state.search_inp.draw_styled(
        d2d,
        hits,
        "set_search",
        search_r,
        search_placeholder,
        false,
        Some(
            TextStyle::default()
                .size(11.0)
                .color(TEXT_PRIMARY)
                .vcenter()
                .nowrap()
                .ellipsis(),
        ),
        &search_style,
        input,
    );
    d2d.draw_icon(
        IconId::Search,
        Rect::new(
            search_r.x + if standalone { 10.0 } else { 8.0 },
            search_r.center_y() - 5.5,
            11.5,
            11.5,
        ),
        if state.search_inp.focused || has_search_q {
            Color::rgb(56, 189, 248)
        } else {
            TEXT_MUTED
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
    if state.nav_indicator_y <= 0.1 || !hits.animations_enabled() {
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
            Color::white(if active { 0.96 } else { 0.64 }),
            1.8,
            1.0,
        );
        d2d.draw_text(
            label,
            Rect::new(r.x + 30.0, r.y, r.w - 34.0, r.h),
            &TextStyle::default()
                .size(11.5)
                .medium()
                .color(Color::white(if active { 0.96 } else { 0.68 }))
                .vcenter()
                .ellipsis(),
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
        Some(
            tr_s(
                "Open SelaBar GitHub repository (github.com/kyyyyraa/SelaBar)",
                "Buka repositori GitHub SelaBar (github.com/kyyyyraa/SelaBar)",
            )
            .to_string(),
        ),
        input,
    );
    if ver_h.hovered {
        d2d.fill_rounded_rect(ver_r, 7.0, Color::white(0.07));
    }
    let ver_col = if ver_h.hovered { Color::white(0.92) } else { TEXT_MUTED };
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
        if ver_h.hovered { Color::white(0.88) } else { TEXT_MUTED },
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
            Rect::new(inner.x, y, (w - 108.0).max(120.0), PAGE_TITLE_H),
            &TextStyle::default()
                .size(16.0)
                .semibold()
                .color(Color::white(0.96))
                .vcenter(),
        );
        let cnt_txt = format!("{} {}", results.len(), tr_s("found", "ditemukan"));
        d2d.draw_text(
            &cnt_txt,
            Rect::new(inner.x + w - 104.0, y, 104.0, PAGE_TITLE_H),
            &TextStyle::default()
                .size(10.5)
                .medium()
                .color(TEXT_MUTED)
                .right()
                .vcenter(),
        );
        y += PAGE_TITLE_H + PAGE_TITLE_GAP;

        if results.is_empty() {
            let msg = if is_id {
                format!("Tidak ada pengaturan cocok untuk \"{}\"", search_query)
            } else {
                format!("No settings match \"{}\"", search_query)
            };
            let hint = tr_s(
                "Try keywords like Language, Voice, Weather, Global Shortcuts, or API Key",
                "Coba kata kunci seperti Bahasa, Suara, Cuaca, Global Shortcuts, atau API Key",
            );
            let msg_st = TextStyle::default()
                .size(12.0)
                .medium()
                .color(TEXT_SECONDARY)
                .center()
                .line_height(17.0);
            let hint_st = TextStyle::default()
                .size(10.5)
                .color(TEXT_MUTED)
                .center()
                .line_height(15.5);
            let text_w = (w - 32.0).max(120.0);
            let (_, msg_h) = d2d.measure_text(&msg, text_w, &msg_st);
            let (_, hint_h) = d2d.measure_text(hint, text_w, &hint_st);
            let msg_h = msg_h.ceil().max(18.0);
            let hint_h = hint_h.ceil().max(16.0);
            let pad_v = 22.0;
            let empty_h = pad_v + 20.0 + 10.0 + msg_h + 6.0 + hint_h + pad_v;
            let empty_r = Rect::new(inner.x, y, w, empty_h);
            draw_card_box(d2d, empty_r);
            d2d.draw_icon(
                IconId::Search,
                Rect::new(empty_r.center_x() - 10.0, empty_r.y + pad_v, 20.0, 20.0),
                Color::white(0.36),
                1.6,
                1.0,
            );
            d2d.draw_text(
                &msg,
                Rect::new(empty_r.x + 16.0, empty_r.y + pad_v + 30.0, text_w, msg_h),
                &msg_st,
            );
            d2d.draw_text(
                hint,
                Rect::new(empty_r.x + 16.0, empty_r.y + pad_v + 30.0 + msg_h + 6.0, text_w, hint_h),
                &hint_st,
            );
            y += empty_h + 12.0;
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
                        Color::white(0.20)
                    } else {
                        Color::white(0.07)
                    },
                );
                let path_txt = if is_id { item.path_id } else { item.path_en };
                let title_txt = if is_id { item.title_id } else { item.title_en };
                let desc_txt = if is_id { item.desc_id } else { item.desc_en };

                let path_w = ((path_txt.chars().count() as f32) * 5.8 + 8.0).clamp(72.0, 178.0);
                let title_w = (cr.w - path_w - 32.0).max(100.0);
                d2d.draw_text(
                    title_txt,
                    Rect::new(cr.x + CARD_PAD_X, cr.y + 9.0, title_w, 19.0),
                    &TextStyle::default()
                        .size(12.2)
                        .semibold()
                        .color(Color::white(0.95))
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_text(
                    path_txt,
                    Rect::new(cr.right() - path_w - CARD_PAD_X, cr.y + 10.0, path_w, 17.0),
                    &TextStyle::default()
                        .size(10.0)
                        .color(TEXT_MUTED)
                        .right()
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_text(
                    desc_txt,
                    Rect::new(cr.x + CARD_PAD_X, cr.y + 31.0, cr.w - CARD_PAD_X * 2.0, 17.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(TEXT_MUTED)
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
        state.section_anim = if hits.animations_enabled() { 0.0 } else { 1.0 };
    }
    if state.section_anim < 1.0 {
        if !hits.animations_enabled() {
            state.section_anim = 1.0;
        } else {
            let k = (1.0 - (-15.0 * input.dt.max(0.001)).exp()).clamp(0.08, 1.0);
            state.section_anim += (1.0 - state.section_anim) * k;
            if (1.0 - state.section_anim) < 0.004 {
                state.section_anim = 1.0;
            }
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
        Rect::new(inner.x, y, w, PAGE_TITLE_H),
        &TextStyle::default()
            .size(16.0)
            .semibold()
            .color(Color::white(0.96))
            .vcenter(),
    );
    y += PAGE_TITLE_H + PAGE_TITLE_GAP;

    match state.section {
        SettingsSection::Notch => {
            y = group_label(d2d, inner.x, y, w, tr_s("Bar Shape", "Bentuk Bar"));
            let shape_top = y;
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
                    CARD_RADIUS,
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
                    CARD_RADIUS,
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
                    Rect::new(cr.x + CARD_PAD_X, prev.bottom() + 6.0, cr.w - 46.0, 16.0),
                    &TextStyle::default()
                        .size(12.0)
                        .semibold()
                        .color(Color::white(if active { 0.96 } else { 0.84 }))
                        .vcenter()
                        .ellipsis(),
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
                    Rect::new(cr.x + CARD_PAD_X, prev.bottom() + 23.0, cr.w - CARD_PAD_X * 2.0, 15.0),
                    &TextStyle::default()
                        .size(10.0)
                        .color(TEXT_MUTED)
                        .vcenter()
                        .ellipsis(),
                );
                if ch.clicked {
                    patch_str(store, ui, "shellMode", mode_key);
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, shape_top, w, shape_h),
                CARD_RADIUS,
                state,
                &["shell_mode"],
                input.now_ms,
            );
            y += shape_h + GROUP_GAP;

            y = group_label(d2d, inner.x, y, w, tr_s("Appearance & Clock", "Tampilan & Jam"));
            let app_top = y;
            let app_h = ROW_H_SINGLE + ROW_H_DETAIL * 2.0;
            draw_card_box(d2d, Rect::new(inner.x, app_top, w, app_h));
            let size_seg_w = (w * 0.46).clamp(168.0, 196.0);
            d2d.draw_text(
                tr_s("Notch Size", "Ukuran Notch"),
                Rect::new(inner.x + CARD_PAD_X, y, (w - size_seg_w - 32.0).max(90.0), ROW_H_SINGLE),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            if let Some(sz) = draw_segmented(
                d2d,
                hits,
                "set_notch_size",
                Rect::new(inner.x + w - size_seg_w - CARD_PAD_X, y + 7.0, size_seg_w, 26.0),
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
            y += ROW_H_SINGLE;
            d2d.draw_line(
                inner.x + CARD_PAD_X,
                y,
                inner.x + w - CARD_PAD_X,
                y,
                1.0,
                Color::white(0.06),
            );
            let tf_seg_w = 144.0_f32;
            let tf_tw = (w - tf_seg_w - 32.0).max(120.0);
            d2d.draw_text(
                tr_s("Clock Format", "Format Jam"),
                Rect::new(inner.x + CARD_PAD_X, y + 8.0, tf_tw, 17.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            d2d.draw_text(
                tr_s("24-Hour (21:30) · 12-Hour (9:30 PM)", "24 Jam (21:30) · 12 Jam (9:30 PM)"),
                Rect::new(inner.x + CARD_PAD_X, y + 26.0, tf_tw, 16.0),
                &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
            );
            if let Some(tf) = draw_segmented(
                d2d,
                hits,
                "set_time_format",
                Rect::new(inner.x + w - tf_seg_w - CARD_PAD_X, y + 13.0, tf_seg_w, 26.0),
                &[("24h", "24h"), ("12h", "12h")],
                &settings.time_format,
                None,
                input,
            ) {
                patch_str(store, ui, "timeFormat", &tf);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(
                inner.x + CARD_PAD_X,
                y,
                inner.x + w - CARD_PAD_X,
                y,
                1.0,
                Color::white(0.06),
            );
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_two_finger_swipe",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("2-Finger Tab Swipe", "Geser 2 Jari Ganti Tab"),
                Some(tr_s(
                    "Slide two fingers on the trackpad to switch notch tabs.",
                    "Geser dua jari di trackpad untuk berpindah tab notch.",
                )),
                settings.two_finger_swipe,
                false,
                input,
            ) {
                patch_bool(store, ui, "twoFingerSwipe", v);
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, app_top, w, app_h),
                CARD_RADIUS,
                state,
                &["notch_size", "time_format", "two_finger_swipe"],
                input.now_ms,
            );
            y = app_top + app_h + GROUP_GAP;

            let active_cards = settings.active_home_card_count();
            let at_card_limit = active_cards >= 4;
            d2d.draw_text(
                tr_s("Home Cards", "Kartu Home"),
                Rect::new(inner.x + 2.0, y, w - 104.0, GROUP_LABEL_H),
                &TextStyle::default().size(11.0).medium().color(TEXT_GROUP).vcenter(),
            );
            let cnt_lbl = format!("{}/4 {}", active_cards, tr_s("active", "aktif"));
            d2d.draw_text(
                &cnt_lbl,
                Rect::new(inner.x + w - 96.0, y, 94.0, GROUP_LABEL_H),
                &TextStyle::default()
                    .size(10.2)
                    .medium()
                    .color(if at_card_limit {
                        Color::rgb(226, 184, 114)
                    } else {
                        TEXT_MUTED
                    })
                    .right()
                    .vcenter(),
            );
            y += GROUP_LABEL_H + GROUP_LABEL_GAP;

            let limit_hint = tr_s(
                "Max 4 cards active — turn off another card first.",
                "Maks. 4 kartu aktif — matikan 1 kartu lain dulu.",
            );
            let card_rows: [(&str, &str, &str, Option<&str>, bool); 5] = [
                ("av", "showAvatar", "Companion", None, settings.show_avatar),
                (
                    "mus",
                    "showMusic",
                    "Now Playing",
                    None,
                    settings.show_music,
                ),
                (
                    "tsk",
                    "showTasks",
                    tr_s("Tasks", "Tugas"),
                    None,
                    settings.show_tasks,
                ),
                (
                    "sta",
                    "showStatus",
                    "Status",
                    Some(tr_s(
                        "Shows mic, camera, battery, and PC usage.",
                        "Menampilkan mikrofon, kamera, baterai, dan beban PC.",
                    )),
                    settings.show_status,
                ),
                (
                    "aiu",
                    "showAiUsage",
                    tr_s("AI Usage", "Kuota AI"),
                    Some(tr_s(
                        "Shows remaining quota for Gemini/AGY, Codex, and Claude.",
                        "Menampilkan sisa kuota Gemini/AGY, Codex, dan Claude.",
                    )),
                    settings.show_ai_usage,
                ),
            ];
            let card_top = y;
            let card_h: f32 = card_rows
                .iter()
                .map(|(_, _, _, det, cur)| {
                    if det.is_some() || (!cur && at_card_limit) {
                        ROW_H_DETAIL
                    } else {
                        ROW_H_SINGLE
                    }
                })
                .sum();
            let card_r = Rect::new(inner.x, card_top, w, card_h);
            draw_card_box(d2d, card_r);

            for (i, (id, key, lbl, detail, cur)) in card_rows.iter().enumerate() {
                let locked = !*cur && at_card_limit;
                let eff_detail = if locked { Some(limit_hint) } else { *detail };
                let rh = if eff_detail.is_some() { ROW_H_DETAIL } else { ROW_H_SINGLE };
                let row_r = Rect::new(inner.x, y, w, rh);
                if i > 0 {
                    d2d.draw_line(
                        row_r.x + CARD_PAD_X,
                        row_r.y,
                        row_r.right() - CARD_PAD_X,
                        row_r.y,
                        1.0,
                        Color::white(0.06),
                    );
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
            draw_highlight_frame(
                d2d,
                card_r,
                CARD_RADIUS,
                state,
                &["home_cards"],
                input.now_ms,
            );
            y = card_top + card_h + GROUP_GAP;

            let ref_idle = "Refresh";
            let ref_run = "Refreshing";
            let ref_btn_w = measure_action_btn_width(d2d, &[ref_idle, ref_run], 11.5, 5.5).max(88.0);
            d2d.draw_text(
                tr_s("AI CLI Quota", "Kuota AI CLI"),
                Rect::new(inner.x + 2.0, y, (w - ref_btn_w - 8.0).max(80.0), GROUP_LABEL_H),
                &TextStyle::default().size(11.0).medium().color(TEXT_GROUP).vcenter(),
            );
            if draw_action_btn(
                d2d,
                hits,
                "set_ai_usage_refresh",
                Rect::new(inner.x + w - ref_btn_w, y - 3.0, ref_btn_w, 22.0),
                &state.act_ai_usage_refresh,
                Some(IconId::Refresh),
                ref_idle,
                ref_run,
                false,
                input,
            ) && state.act_ai_usage_refresh.try_start(input.now_ms, 35_000)
            {
                let u = ui.clone();
                rt.spawn(async move {
                    let items = ai_usage::collect_ai_usage_fresh().await;
                    u.send(UiEvent::AiLimitsUpdated(items));
                });
            }
            y += GROUP_LABEL_H + GROUP_LABEL_GAP;

            let scanning_lbl = tr_s("Checking local quota...", "Memeriksa kuota lokal...");
            let quota_running = state.act_ai_usage_refresh.is_running();
            let quota_alpha = state.act_ai_usage_refresh.result_alpha(input.now_ms);
            let rows: Vec<(&str, &str, String, bool)> = if ai_limits.is_empty() {
                vec![
                    ("agy", "Gemini / Antigravity (AGY)", scanning_lbl.to_string(), false),
                    ("codex", "OpenAI GPT / Codex CLI", scanning_lbl.to_string(), false),
                    ("claude", "Claude Code", scanning_lbl.to_string(), false),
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
                        let det = if quota_running {
                            scanning_lbl.to_string()
                        } else if item.detail.is_empty() {
                            item.plan_label.clone()
                        } else {
                            item.detail.clone()
                        };
                        (item.id.as_str(), pname, det, item.installed)
                    })
                    .collect()
            };
            let cli_top = y;
            let cli_h = rows.len() as f32 * ROW_H_DETAIL;
            draw_card_box(d2d, Rect::new(inner.x, cli_top, w, cli_h));
            for (i, (pid, pname, detail, is_installed)) in rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, ROW_H_DETAIL);
                if i > 0 {
                    d2d.draw_line(
                        row_r.x + CARD_PAD_X,
                        row_r.y,
                        row_r.right() - CARD_PAD_X,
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
                let badge_r = Rect::new(row_r.x + CARD_PAD_X, row_r.center_y() - 12.0, 24.0, 24.0);
                d2d.fill_rounded_rect(badge_r, 7.0, Color::white(if dis { 0.04 } else { 0.07 }));
                d2d.stroke_rounded_rect(badge_r, 7.0, 1.0, Color::white(0.08));
                d2d.draw_icon(
                    brand_icon,
                    badge_r.inset(4.5, 4.5),
                    Color::white(if dis { 0.48 } else { 0.90 }),
                    1.6,
                    1.0,
                );
                let tx = badge_r.right() + 10.0;
                let tw = (row_r.w - 46.0 - 54.0).max(80.0);
                d2d.draw_text(
                    pname,
                    Rect::new(tx, row_r.y + 8.0, tw, 17.0),
                    &TextStyle::default()
                        .size(12.0)
                        .medium()
                        .color(if dis { TEXT_DISABLED } else { TEXT_PRIMARY })
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_text(
                    detail.as_str(),
                    Rect::new(tx, row_r.y + 26.0, tw, 16.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(TEXT_MUTED.with_alpha(TEXT_MUTED.a * quota_alpha))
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
                y += ROW_H_DETAIL;
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, cli_top, w, cli_h),
                CARD_RADIUS,
                state,
                &["ai_usage"],
                input.now_ms,
            );
            y = cli_top + cli_h + GROUP_GAP;

            y = group_label(d2d, inner.x, y, w, tr_s("Closed Notch", "Notch Tertutup"));
            let closed_rows: [(&str, &str, &str, &str, bool); 2] = [
                (
                    "set_closed_lyr",
                    "lyricsOnClosed",
                    tr_s("Lyrics on Closed Notch", "Lirik di Notch Tertutup"),
                    tr_s(
                        "Shows the active lyric line instead of the clock while music plays.",
                        "Menampilkan baris lirik menggantikan jam saat musik diputar.",
                    ),
                    settings.lyrics_on_closed,
                ),
                (
                    "set_cap_ss",
                    "catchScreenshots",
                    tr_s("Catch Screenshots", "Tangkap Screenshot"),
                    tr_s(
                        "Saves new screenshots straight into the notch shelf.",
                        "Menyimpan screenshot baru langsung ke rak notch.",
                    ),
                    settings.catch_screenshots,
                ),
            ];
            let closed_top = y;
            let closed_h = closed_rows.len() as f32 * ROW_H_DETAIL;
            draw_card_box(d2d, Rect::new(inner.x, closed_top, w, closed_h));
            for (i, (hit_id, key, lbl, detail, cur)) in closed_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, ROW_H_DETAIL);
                if i > 0 {
                    d2d.draw_line(
                        row_r.x + CARD_PAD_X,
                        row_r.y,
                        row_r.right() - CARD_PAD_X,
                        row_r.y,
                        1.0,
                        Color::white(0.06),
                    );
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
                y += ROW_H_DETAIL;
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, closed_top, w, closed_h),
                CARD_RADIUS,
                state,
                &["lyrics_on_closed", "catch_screenshots"],
                input.now_ms,
            );
        }

        SettingsSection::Companion => {
            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s("Character & Behavior", "Karakter & Perilaku"),
            );
            let comp_top = y;
            let char_h = 68.0;
            let mode_h = ROW_H_SINGLE;
            let sleep_h = ROW_H_SINGLE;
            let dur_h = ROW_H_SINGLE;
            let photo_row_h = if settings.avatar == "photo" { ROW_H_SINGLE } else { 0.0 };
            let card_h = char_h + mode_h + sleep_h + dur_h + photo_row_h;
            draw_card_box(d2d, Rect::new(inner.x, comp_top, w, card_h));

            // 1. Character circular row
            d2d.draw_text(
                tr_s("Character", "Karakter"),
                Rect::new(inner.x + CARD_PAD_X, y + 6.0, w - 24.0, 18.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter(),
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
                let tip = if is_id {
                    format!("Ganti karakter ke {}", lbl)
                } else {
                    format!("Switch character to {}", lbl)
                };
                let h = hits.register(
                    format!("set_av_{}", id),
                    cell,
                    CursorKind::Pointer,
                    Some(tip),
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
            // 8th custom photo circle button
            let p_cell = Rect::new(ax, ay, 32.0, 32.0);
            let p_act = settings.avatar == "photo";
            let ph = hits.register(
                "set_av_photo",
                p_cell,
                CursorKind::Pointer,
                Some(tr_s("Use custom photo", "Pakai foto sendiri").to_string()),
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
                    Color::white(if ph.hovered { 0.94 } else { 0.72 }),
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
                d2d.draw_line(inner.x + CARD_PAD_X, y, inner.x + w - CARD_PAD_X, y, 1.0, Color::white(0.06));
                d2d.draw_text(
                    tr_s("Custom Photo", "Foto Sendiri"),
                    Rect::new(inner.x + CARD_PAD_X, y, w - 144.0, photo_row_h),
                    &TextStyle::default().size(12.0).color(TEXT_PRIMARY).vcenter(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_pick_photo",
                    Rect::new(inner.x + w - 126.0, y + 8.0, 114.0, 24.0),
                    if custom_photo.is_empty() {
                        tr_s("Choose Photo...", "Pilih Foto...")
                    } else {
                        tr_s("Change Photo...", "Ganti Foto...")
                    },
                    false,
                    Some(accent),
                    input,
                ) {
                    pick_photo_bg(ui.get_hwnd(), ui);
                }
                y += photo_row_h;
            }

            // 2. Mode segmented row
            let seg4_w = (w - 144.0).clamp(228.0, 264.0);
            d2d.draw_line(inner.x + CARD_PAD_X, y, inner.x + w - CARD_PAD_X, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Mode",
                Rect::new(inner.x + CARD_PAD_X, y, (w - seg4_w - 32.0).max(80.0), mode_h),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            if let Some(m) = draw_segmented(
                d2d,
                hits,
                "set_cmode",
                Rect::new(inner.x + w - seg4_w - CARD_PAD_X, y + 7.0, seg4_w, 26.0),
                &[
                    ("time", tr_s("Time", "Jam")),
                    ("focus", "Focus"),
                    ("calendar", tr_s("Calendar", "Kalender")),
                    ("sleep", tr_s("Sleep", "Tidur")),
                ],
                &settings.companion_mode,
                None,
                input,
            ) {
                patch_str(store, ui, "companionMode", &m);
            }
            y += mode_h;

            // 2b. Auto Sleep segmented row
            d2d.draw_line(inner.x + CARD_PAD_X, y, inner.x + w - CARD_PAD_X, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                tr_s("Auto Sleep", "Tidur Otomatis"),
                Rect::new(inner.x + CARD_PAD_X, y, (w - seg4_w - 32.0).max(80.0), sleep_h),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            let sleep_val = match settings.companion_sleeps.as_str() {
                "time" => "night",
                other => other,
            };
            if let Some(slp) = draw_segmented(
                d2d,
                hits,
                "set_csleep",
                Rect::new(inner.x + w - seg4_w - CARD_PAD_X, y + 7.0, seg4_w, 26.0),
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
            d2d.draw_line(inner.x + CARD_PAD_X, y, inner.x + w - CARD_PAD_X, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                tr_s("Focus Duration", "Durasi Focus"),
                Rect::new(inner.x + CARD_PAD_X, y, (w - 208.0).max(90.0), dur_h),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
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
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, comp_top, w, card_h),
                CARD_RADIUS,
                state,
                &["avatar", "companion_mode", "companion_sleeps", "focus_minutes"],
                input.now_ms,
            );
            y = comp_top + card_h + GROUP_GAP;

            // 4. Weather inside Companion + Multi-City Picker
            y = group_label(d2d, inner.x, y, w, tr_s("Weather", "Cuaca"));
            let w_top = y;
            let w_toggle_h = ROW_H_DETAIL;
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
            draw_card_box(d2d, Rect::new(inner.x, w_top, w, w_toggle_h + w_loc_h));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_weather_show",
                Rect::new(inner.x, y, w, w_toggle_h),
                tr_s("Weather in Companion Card", "Cuaca di Kartu Companion"),
                Some(tr_s(
                    "Shows temperature next to the clock; click for hourly forecast.",
                    "Menampilkan suhu di sebelah jam; klik untuk ramalan per jam.",
                )),
                settings.show_weather,
                false,
                input,
            ) {
                patch_bool(store, ui, "showWeather", v);
            }
            y += w_toggle_h;

            if settings.show_weather {
                d2d.draw_line(inner.x + CARD_PAD_X, y, inner.x + w - CARD_PAD_X, y, 1.0, Color::white(0.06));
                let cx = inner.x + CARD_PAD_X;
                let cw = w - CARD_PAD_X * 2.0;
                let search_r = Rect::new(cx, y + 10.0, cw, 30.0);
                let mut s_style = TextInputStyle::capsule(30.0);
                s_style.pad_left = 30.0;
                s_style.pad_right = if q_trim.is_empty() { 14.0 } else { 30.0 };
                let s_act = state.weather_loc_inp.draw_styled(
                    d2d,
                    hits,
                    "set_weather_loc",
                    search_r,
                    tr_s("Search city to add...", "Cari dan tambah kota..."),
                    false,
                    Some(TextStyle::default().size(11.5).color(TEXT_PRIMARY).vcenter().nowrap()),
                    &s_style,
                    input,
                );
                d2d.draw_icon(
                    IconId::Search,
                    Rect::new(search_r.x + 10.0, search_r.center_y() - 6.5, 13.0, 13.0),
                    TEXT_MUTED,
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
                        TEXT_MUTED,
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
                            &TextStyle::default().size(11.0).color(TEXT_MUTED).center().vcenter(),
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
                            &TextStyle::default().size(11.0).color(TEXT_MUTED).center().vcenter(),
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
                                Rect::new(cr.x + CARD_PAD_X, cr.y + 3.0, cr.w - 42.0, 16.0),
                                &TextStyle::default()
                                    .size(11.5)
                                    .semibold()
                                    .color(Color::white(0.95))
                                    .vcenter()
                                    .ellipsis(),
                            );
                            d2d.draw_text(
                                &sub,
                                Rect::new(cr.x + CARD_PAD_X, cr.y + 19.0, cr.w - 42.0, 14.0),
                                &TextStyle::default()
                                    .size(10.0)
                                    .color(TEXT_MUTED)
                                    .vcenter()
                                    .ellipsis(),
                            );
                            d2d.draw_icon(
                                IconId::Plus,
                                Rect::new(cr.right() - 26.0, cr.center_y() - 6.0, 12.0, 12.0),
                                Color::white(if ch.hovered { 0.96 } else { 0.62 }),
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
                                    .color(Color::white(0.88))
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
                                .color(Color::white(0.86))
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
                        &TextStyle::default().size(10.0).color(accent).vcenter().ellipsis(),
                    );
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, w_top, w, w_toggle_h + w_loc_h),
                CARD_RADIUS,
                state,
                &["weather"],
                input.now_ms,
            );
            y = w_top + w_toggle_h + w_loc_h + GROUP_GAP;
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
                Some(
                    tr_s(
                        "Click to open or close SOUL.md editor",
                        "Klik untuk buka atau tutup editor SOUL.md",
                    )
                    .to_string(),
                ),
                input,
            );
            let mem_h = hits.register(
                "set_asst_card_mem",
                mem_r,
                CursorKind::Pointer,
                Some(
                    tr_s(
                        "Click to open or close Memory list",
                        "Klik untuk buka atau tutup daftar Memori",
                    )
                    .to_string(),
                ),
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
            draw_highlight_frame(d2d, soul_r, 18.0, state, &["soul_md"], input.now_ms);
            draw_highlight_frame(d2d, mem_r, 18.0, state, &["ai_memory"], input.now_ms);
            y += card_h + GROUP_GAP;

            // 2. Expanded Editor Panel ONLY when user clicks SOUL or MEMORY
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
            let rx = inner.x + CARD_PAD_X;
            let rw = w - CARD_PAD_X * 2.0;
            match state.assistant_card {
                Some(AssistantCard::Soul) => {
                    let soul_path = store.soul_md_path();
                    let soul_has_content = !state.soul_inp.text.trim().is_empty()
                        || std::fs::metadata(&soul_path)
                            .map(|m| m.len() > 0)
                            .unwrap_or(false);
                    let soul_msg_st = TextStyle::default()
                        .size(10.2)
                        .color(Color::rgb(134, 211, 174))
                        .line_height(14.5);
                    let msg_h = if state.soul_msg.is_empty() {
                        0.0
                    } else {
                        let (_, mh) = d2d.measure_text(&state.soul_msg, rw, &soul_msg_st);
                        8.0 + mh.ceil().max(15.0)
                    };
                    let p_top = y;
                    let p_h = 12.0 + 36.0 + 114.0 + msg_h + 12.0;
                    draw_card_box(d2d, Rect::new(inner.x, p_top, w, p_h));
                    y += 12.0;

                    let right_btns_w = if soul_has_content { 126.0 } else { 96.0 };
                    d2d.draw_text(
                        tr_s("SOUL.md · Assistant Persona", "SOUL.md · Kepribadian Asisten"),
                        Rect::new(rx, y + 1.0, (rw - right_btns_w - 8.0).max(80.0), 16.0),
                        &TextStyle::default().size(12.0).semibold().color(TEXT_PRIMARY).vcenter().ellipsis(),
                    );
                    d2d.draw_text(
                        tr_s(
                            "Write tone and personal instructions for the assistant.",
                            "Tulis gaya bahasa atau instruksi pribadi asisten.",
                        ),
                        Rect::new(rx, y + 17.0, (rw - right_btns_w - 8.0).max(80.0), 15.0),
                        &TextStyle::default().size(10.2).color(TEXT_MUTED).ellipsis(),
                    );

                    let save_r = Rect::new(rx + rw - 66.0, y + 2.0, 66.0, 24.0);
                    let open_r = Rect::new(save_r.x - 30.0, y + 2.0, 24.0, 24.0);
                    if soul_has_content {
                        let ref_r = Rect::new(open_r.x - 28.0, y + 2.0, 24.0, 24.0);
                        d2d.fill_circle(ref_r.center_x(), ref_r.center_y(), 11.5, Color::white(0.065));
                        if draw_action_icon_btn(
                            d2d,
                            hits,
                            "set_soul_reload",
                            ref_r,
                            &state.act_soul_reload,
                            IconId::Refresh,
                            12.0,
                            Color::white(0.76),
                            Color::white(0.15),
                            Some(tr_s("Reload SOUL.md", "Muat ulang SOUL.md")),
                            input,
                        ) && state.act_soul_reload.try_start(input.now_ms, 8_000)
                        {
                            state.soul_msg = tr_s("Reloading SOUL.md...", "Memuat ulang SOUL.md...").to_string();
                            let st_c = store.clone();
                            let u_c = ui.clone();
                            rt.spawn_blocking(move || {
                                let path = st_c.soul_md_path();
                                let text = st_c.read_soul_md();
                                let date_str = format_mm_dd_yy_from_meta(&path);
                                u_c.send(UiEvent::SoulMdReloaded {
                                    text,
                                    date_str,
                                    ok: true,
                                    err: String::new(),
                                });
                            });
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
                        Some(tr_s("Open SOUL.md file", "Buka file SOUL.md")),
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
                        "Save",
                        input,
                    );

                    y += 36.0;
                    state.soul_inp.multiline = true;
                    state.soul_inp.top_align = true;
                    state.soul_inp.enter_inserts_newline = true;
                    let soul_st = TextStyle::default()
                        .size(11.0)
                        .color(TEXT_PRIMARY)
                        .line_height(15.5);
                    let soul_act = state.soul_inp.draw(
                        d2d,
                        hits,
                        "set_soul_md",
                        Rect::new(rx, y, rw, 114.0),
                        tr_s(
                            "Example: Always reply concisely in a casual tone.",
                            "Contoh: Selalu jawab ringkas, santai, pakai Bahasa Indonesia.",
                        ),
                        false,
                        Some(soul_st),
                        input,
                    );
                    if save_clicked || soul_act.submitted {
                        match store.write_soul_md(&state.soul_inp.text) {
                            Ok(p) => {
                                state.soul_date_str = format_mm_dd_yy_from_meta(&p);
                                state.soul_msg = tr_s("SOUL.md saved ✓", "SOUL.md tersimpan ✓").to_string();
                            }
                            Err(e) => state.soul_msg = e,
                        }
                    }
                    y += 114.0;
                    if !state.soul_msg.is_empty() {
                        let a = state.act_soul_reload.result_alpha(input.now_ms);
                        d2d.draw_text(
                            &state.soul_msg,
                            Rect::new(rx, y + 8.0, rw, (msg_h - 8.0).max(15.0)),
                            &TextStyle::default()
                                .size(10.2)
                                .color(Color::rgb(134, 211, 174).with_alpha(a))
                                .line_height(14.5),
                        );
                    }
                    y = p_top + p_h + GROUP_GAP;
                }
                Some(AssistantCard::Memory) => {
                    const MEM_CATS: [(&str, &str, &str, Color); 4] = [
                        ("umum", "General", "Umum", Color::rgb(59, 130, 246)),
                        ("profil", "Profile", "Profil", Color::rgb(168, 85, 247)),
                        ("preferensi", "Preferences", "Preferensi", Color::rgb(236, 72, 153)),
                        ("proyek", "Projects", "Proyek", Color::rgb(245, 158, 11)),
                    ];
                    let cat_color = |raw: &str| -> (&str, Color) {
                        for &(k, en_lbl, id_lbl, col) in &MEM_CATS {
                            if raw.trim().eq_ignore_ascii_case(k) {
                                return (if is_id { id_lbl } else { en_lbl }, col);
                            }
                        }
                        (if is_id { "Umum" } else { "General" }, Color::rgb(59, 130, 246))
                    };

                    state.mem_fact_inp.multiline = true;
                    state.mem_fact_inp.top_align = true;
                    state.mem_fact_inp.enter_inserts_newline = false;
                    let mem_inp_st = TextStyle::default()
                        .size(11.0)
                        .color(TEXT_PRIMARY)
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
                        28.0
                    } else {
                        shown_items.len() as f32 * 31.0
                    };
                    let mem_msg_st = TextStyle::default()
                        .size(10.0)
                        .color(Color::rgb(134, 211, 174))
                        .line_height(14.0);
                    let msg_h = if state.mem_msg.is_empty() {
                        0.0
                    } else {
                        let (_, mh) = d2d.measure_text(&state.mem_msg, rw, &mem_msg_st);
                        6.0 + mh.ceil().max(15.0)
                    };
                    let p_top = y;
                    let p_h = 42.0 + mem_inp_h + 8.0 + subbar_h + list_h + msg_h + 12.0;
                    draw_card_box(d2d, Rect::new(inner.x, p_top, w, p_h));
                    y += 10.0;

                    let is_edit_mode = state.mem_editing_id.is_some();
                    let cur_cat_idx = state.mem_cat_idx % MEM_CATS.len();
                    let cur_cat = MEM_CATS[cur_cat_idx].0;

                    let title_x = rx;
                    d2d.draw_text(
                        "MEMORY",
                        Rect::new(title_x, y + 2.0, 74.0, 20.0),
                        &TextStyle::default().size(12.5).semibold().color(TEXT_PRIMARY).vcenter(),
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
                            Some(tr_s("Cancel editing memory", "Batal edit memori").to_string()),
                            input,
                        );
                        if eh.clicked {
                            state.mem_editing_id = None;
                            state.mem_fact_inp.clear();
                        }
                    }

                    let save_lbl = if is_edit_mode { "Update" } else { "Save" };
                    let save_r = Rect::new(rx + rw - 70.0, y, 70.0, 24.0);
                    let add_mem_clicked = draw_primary_btn(
                        d2d,
                        hits,
                        "set_mem_add",
                        save_r,
                        save_lbl,
                        input,
                    );

                    let mut chip_widths = [18.0f32; 4];
                    for (ci, (_, en_lbl, id_lbl, _)) in MEM_CATS.iter().enumerate() {
                        if ci == cur_cat_idx {
                            let clbl = if is_id { *id_lbl } else { *en_lbl };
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
                    for (ci, (_, en_lbl, id_lbl, ccol)) in MEM_CATS.iter().enumerate() {
                        let clbl = if is_id { *id_lbl } else { *en_lbl };
                        let cr = chip_rects[ci];
                        let ch = hits.register(
                            format!("set_mem_cat_{}", ci),
                            cr,
                            CursorKind::Pointer,
                            Some(format!("{}: {}", tr_s("Category", "Kategori"), clbl)),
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

                    let mem_act = state.mem_fact_inp.draw(
                        d2d,
                        hits,
                        "set_mem_inp",
                        Rect::new(rx, y, rw, mem_inp_h),
                        tr_s(
                            "Add a fact... (Enter to save, Shift+Enter for new line)",
                            "Tambah fakta... (Enter simpan, Shift+Enter baris baru)",
                        ),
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
                                    tr_s("Memory updated ✓", "Memori diperbarui ✓").to_string()
                                } else {
                                    tr_s("Failed to update memory.", "Gagal memperbarui memori.").to_string()
                                };
                            } else {
                                let saved = memory::save(store, Some(ui), &fact, cur_cat);
                                state.mem_msg = if saved.is_some() {
                                    tr_s("Memory saved ✓", "Memori tersimpan ✓").to_string()
                                } else {
                                    tr_s("Failed to save memory.", "Gagal menyimpan memori.").to_string()
                                };
                            }
                            state.mem_fact_inp.clear();
                            state.mem_items = memory::load(store);
                        }
                    }
                    y += mem_inp_h + 8.0;

                    if shown_items.is_empty() {
                        d2d.draw_text(
                            tr_s(
                                "No saved memories yet. Add a fact above or mention it in chat.",
                                "Belum ada memori tersimpan. Tulis fakta di atas atau lewat obrolan AI.",
                            ),
                            Rect::new(rx, y, rw, 24.0),
                            &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
                        );
                        y += 28.0;
                    } else {
                        d2d.draw_text(
                            &format!("{} {}", state.mem_items.len(), tr_s("saved", "tersimpan")),
                            Rect::new(rx + 2.0, y, rw - 32.0, 18.0),
                            &TextStyle::default().size(10.0).color(TEXT_MUTED).vcenter(),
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
                            TEXT_MUTED,
                            Color::rgba(239, 68, 68, 0.24),
                            Some(tr_s("Delete all memories", "Hapus semua memori")),
                            input,
                        ) {
                            memory::clear(store, Some(ui));
                            state.mem_items.clear();
                            state.mem_editing_id = None;
                            state.mem_fact_inp.clear();
                            state.mem_msg = tr_s("All memories cleared.", "Semua memori dibersihkan.").to_string();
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
                                        Color::white(0.66)
                                    },
                                    cat_col.with_alpha(0.22),
                                    Some(tr_s("Edit this memory", "Edit memori ini")),
                                    input,
                                ) {
                                    state.mem_editing_id = Some(item.id.clone());
                                    state.mem_fact_inp.set_text(&item.fact);
                                    if let Some(ci) = MEM_CATS
                                        .iter()
                                        .position(|&(k, _, _, _)| k.eq_ignore_ascii_case(&item.category))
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
                                    Some(tr_s("Delete this memory", "Hapus memori ini").to_string()),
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
                                        .color(if dh.hovered { Color::rgb(248, 113, 113) } else { TEXT_MUTED })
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
                                        tr_s("Memory deleted.", "Memori dihapus.").to_string()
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
                            Rect::new(rx, y + 6.0, rw, (msg_h - 6.0).max(15.0)),
                            &mem_msg_st,
                        );
                    }
                    y = p_top + p_h + GROUP_GAP;
                }
                None => {}
            }

            // 3. AI Provider & Model Card (exact content-driven height)
            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s("AI Provider & Model", "Penyedia AI & Model"),
            );

            let cur_tab = state.ai_provider_tab;
            let dd_options: Vec<(String, String)> = match cur_tab {
                0 => {
                    let mut opts: Vec<(String, String)> = vec![(
                        router::GEMINI_AUTO_MODEL.to_string(),
                        tr_s(
                            "Auto · Recommended",
                            "Otomatis · Disarankan",
                        )
                        .to_string(),
                    )];
                    let curated_tag = |id: &str| -> Option<&'static str> {
                        router::GEMINI_CURATED_MODELS
                            .iter()
                            .find(|(cid, _)| cid.eq_ignore_ascii_case(id))
                            // The model name is already on the left.
                            .map(|(_, tag)| tag.rsplit(" · ").next().unwrap_or(tag))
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
                            opts.push((id.to_string(), curated_tag(id).unwrap_or(tag).to_string()));
                        }
                    }
                    opts
                }
                1 => {
                    let mut opts: Vec<(String, String)> = [
                        ("gpt-4o-mini", tr_s("OpenAI · Fast", "OpenAI · Cepat")),
                        ("gpt-4o", tr_s("OpenAI · Capable", "OpenAI · Pintar")),
                        ("llama-3.3-70b-versatile", tr_s("Groq · Fast", "Groq · Cepat")),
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

            // Sum exact drawn row increments so the card fits snugly with zero stray space.
            let form_h = match cur_tab {
                0 => 22.0 + 34.0 + 22.0,          // Gemini: key label + key input + model label
                1 => 28.0 + 30.0 + 32.0 + 22.0,   // OpenAI: presets + url + key + model label
                _ => 30.0 + 32.0 + 22.0,          // Router: url + key + model label
            };
            let router_msg_st = TextStyle::default().size(10.5).line_height(15.0);
            let msg_extra = if state.router_msg.is_empty() {
                0.0
            } else {
                let (_, mh) = d2d.measure_text(&state.router_msg, rw, &router_msg_st);
                8.0 + mh.ceil().max(16.0)
            };
            let card_top = y;
            let card_h = 12.0 + 32.0 + 50.0 + form_h + 33.0 + dd_panel_h + 16.0 + 26.0 + msg_extra + 12.0;
            draw_card_box(d2d, Rect::new(inner.x, card_top, w, card_h));
            y += 12.0;

            let prio_seg_w = 248.0_f32.min((rw * 0.66).max(160.0));
            let prio_lbl_w = (rw - prio_seg_w - 8.0).max(60.0);
            d2d.draw_text(
                tr_s("Primary Provider", "Prioritas Utama"),
                Rect::new(rx, y, prio_lbl_w, 24.0),
                &TextStyle::default().size(11.5).medium().color(TEXT_SECONDARY).vcenter().ellipsis(),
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

            let p_tabs: [(usize, IconId, &str); 3] = [
                (0, IconId::LogoGemini, "Gemini API"),
                (1, IconId::LogoOpenAi, "OpenAI / Groq"),
                (2, IconId::Globe, "Local Router"),
            ];
            let pt_gap = 8.0;
            let pt_w = ((rw - pt_gap * 2.0) / 3.0).max(80.0);
            let (pt_pos, pt_stretch) =
                hits.step_segmented("set_ai_ptab", state.ai_provider_tab as f32, input.dt);

            // Base slot shells + hover
            let mut pt_hits = [crate::ui::widgets::HitResult::default(); 3];
            for (idx, _, _) in p_tabs {
                let tr_r = Rect::new(rx + idx as f32 * (pt_w + pt_gap), y, pt_w, 30.0);
                let hit_id = format!("set_ai_ptab_{}", idx);
                let th = hits.register(hit_id.clone(), tr_r, CursorKind::Pointer, None, input);
                let (hov, _) = hits.step_btn_motion(&hit_id, th.hovered && state.ai_provider_tab != idx, false, input.dt);
                d2d.fill_rounded_rect(tr_r, 9.0, Color::white(0.025 + 0.04 * hov));
                d2d.stroke_rounded_rect(tr_r, 9.0, 1.0, Color::white(0.07));
                pt_hits[idx] = th;
            }
            // Liquid gliding active sub-tab pill
            let pt_step = pt_w + pt_gap;
            let pt_mag = pt_stretch.abs();
            let pt_pill_w = (pt_w + (pt_mag * pt_w * 0.45).min(pt_w * 0.25)).min(rw);
            let pt_pill_h = (30.0 - pt_mag * 2.6).max(26.0);
            let pt_cx = rx + pt_pos * pt_step + pt_w * 0.5 + pt_stretch * pt_w * 0.14;
            let pt_px = (pt_cx - pt_pill_w * 0.5).clamp(rx, (rx + rw - pt_pill_w).max(rx));
            let pt_pill = Rect::new(pt_px, y + (30.0 - pt_pill_h) * 0.5, pt_pill_w, pt_pill_h);
            d2d.fill_rounded_rect(pt_pill, 9.0, Color::white(0.11));
            d2d.stroke_rounded_rect(pt_pill, 9.0, 1.0, Color::white(0.24));

            for (idx, p_icon, p_lbl) in p_tabs {
                let tr_r = Rect::new(rx + idx as f32 * (pt_w + pt_gap), y, pt_w, 30.0);
                let act_w = (1.0 - (pt_pos - idx as f32).abs()).clamp(0.0, 1.0);
                let th = pt_hits[idx];
                d2d.draw_icon(
                    p_icon,
                    Rect::new(tr_r.x + 10.0, tr_r.center_y() - 6.5, 13.0, 13.0),
                    Color::white(0.64 + 0.30 * act_w),
                    1.8,
                    1.0,
                );
                d2d.draw_text(
                    p_lbl,
                    Rect::new(tr_r.x + 28.0, tr_r.y, tr_r.w - 34.0, tr_r.h),
                    &TextStyle::default()
                        .size(11.0)
                        .semibold()
                        .color(Color::white(0.68 + 0.28 * act_w))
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

            if cur_tab == 0 {
                d2d.draw_text(
                    tr_s("1. Paste Gemini API Key", "1. Tempel Gemini API Key"),
                    Rect::new(rx, y, rw - 118.0, 18.0),
                    &TextStyle::default().size(11.2).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_g_getkey",
                    Rect::new(rx + rw - 110.0, y - 2.0, 110.0, 20.0),
                    tr_s("Get API Key ↗", "Buat API Key ↗"),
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
                    tr_s(
                        "Paste Google AI Studio key here (AIzaSy...)",
                        "Tempel kunci Google AI Studio di sini (AIzaSy...)",
                    ),
                    true,
                    None,
                    input,
                );
                y += 34.0;

                d2d.draw_text(
                    tr_s("2. Choose Gemini Model", "2. Pilih Model Gemini"),
                    Rect::new(rx, y, rw, 18.0),
                    &TextStyle::default().size(11.2).medium().color(TEXT_PRIMARY).vcenter(),
                );
                y += 22.0;
            } else if cur_tab == 1 {
                d2d.draw_text(
                    tr_s("Quick presets:", "Preset cepat:"),
                    Rect::new(rx, y, 82.0, 22.0),
                    &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter(),
                );
                let mut px = rx + 84.0;
                for (pid, plbl, purl, pmod, pw) in [
                    ("oa", "OpenAI", "https://api.openai.com/v1", "gpt-4o-mini", 70.0),
                    ("gq", "Groq", "https://api.groq.com/openai/v1", "llama-3.3-70b-versatile", 62.0),
                    ("or", "OpenRouter", "https://openrouter.ai/api/v1", "openai/gpt-4o-mini", 84.0),
                ] {
                    if draw_pill_btn(
                        d2d,
                        hits,
                        &format!("set_oa_pre_{}", pid),
                        Rect::new(px, y, pw, 22.0),
                        plbl,
                        state.openai_url_inp.text.trim() == purl,
                        None,
                        input,
                    ) {
                        state.openai_url_inp.set_text(purl);
                        state.openai_model_inp.set_text(pmod);
                    }
                    px += pw + 6.0;
                }
                y += 28.0;
                d2d.draw_text(
                    "Endpoint URL",
                    Rect::new(rx, y, 92.0, 24.0),
                    &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter(),
                );
                state.openai_url_inp.draw(d2d, hits, "set_oa_url", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "https://api.openai.com/v1", false, None, input);
                y += 30.0;
                d2d.draw_text("API Key", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter());
                state.openai_key_inp.draw(d2d, hits, "set_oa_key", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "sk-... / gsk_...", true, None, input);
                y += 32.0;
                d2d.draw_text("Model", Rect::new(rx, y, rw, 18.0), &TextStyle::default().size(11.2).medium().color(TEXT_PRIMARY).vcenter());
                y += 22.0;
            } else {
                d2d.draw_text(
                    "Router URL",
                    Rect::new(rx, y, 92.0, 24.0),
                    &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter(),
                );
                state.router_url_inp.draw(d2d, hits, "set_r_url", Rect::new(rx + 96.0, y, rw - 96.0, 25.0), "http://127.0.0.1:11434/v1", false, None, input);
                y += 30.0;
                d2d.draw_text("API Key", Rect::new(rx, y, 92.0, 24.0), &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter());
                state.router_key_inp.draw(
                    d2d,
                    hits,
                    "set_r_key",
                    Rect::new(rx + 96.0, y, rw - 96.0, 25.0),
                    tr_s("Optional for localhost", "Opsional untuk localhost"),
                    true,
                    None,
                    input,
                );
                y += 32.0;
                d2d.draw_text(
                    "Default Model",
                    Rect::new(rx, y, rw, 18.0),
                    &TextStyle::default().size(11.2).medium().color(TEXT_PRIMARY).vcenter(),
                );
                y += 22.0;
            }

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
                        tr_s("auto · Automatic Selection", "auto · Pemilihan Otomatis").to_string()
                    }
                } else if cur_model_txt.is_empty() {
                    tr_s("Choose model...", "Pilih model...").to_string()
                } else {
                    cur_model_txt.clone()
                };
                d2d.draw_text(
                    &dd_label,
                    Rect::new(main_r.x + 10.0, main_r.y, main_r.w - 30.0, main_r.h),
                    &TextStyle::default().size(11.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
                );
                d2d.draw_icon(
                    IconId::ChevronDown,
                    Rect::new(main_r.right() - 19.0, main_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.70),
                    1.8,
                    1.0,
                );
                if dd_h.clicked {
                    state.model_dropdown_open = !state.model_dropdown_open;
                }
            } else {
                match cur_tab {
                    0 => {
                        state.gemini_model_inp.draw(
                            d2d,
                            hits,
                            "set_g_mod",
                            main_r,
                            tr_s("Type Gemini model ID...", "Ketik ID model Gemini..."),
                            false,
                            None,
                            input,
                        );
                    }
                    1 => {
                        state.openai_model_inp.draw(
                            d2d,
                            hits,
                            "set_oa_mod",
                            main_r,
                            tr_s("Type OpenAI/Groq model ID...", "Ketik ID model OpenAI/Groq..."),
                            false,
                            None,
                            input,
                        );
                    }
                    _ => {
                        state.router_model_inp.draw(
                            d2d,
                            hits,
                            "set_r_mod",
                            main_r,
                            tr_s("Type Router model ID...", "Ketik ID model Router..."),
                            false,
                            None,
                            input,
                        );
                    }
                }
            }
            if draw_pill_btn(
                d2d,
                hits,
                "set_ai_mod_custom_toggle",
                Rect::new(main_r.right() + 8.0, y + 1.0, toggle_w, 25.0),
                if state.model_custom_mode {
                    tr_s("List", "Daftar")
                } else {
                    "Custom"
                },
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
                            .color(Color::white(if is_sel { 0.98 } else { 0.82 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    d2d.draw_text(
                        m_tag,
                        Rect::new(opt_r.right() - 124.0, opt_r.y, 118.0, opt_r.h),
                        &TextStyle::default()
                            .size(9.8)
                            .color(TEXT_MUTED)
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

            let test_idle = match cur_tab {
                0 => "Save & Test Gemini",
                1 => "Save & Test OpenAI",
                _ => "Save & Test Router",
            };
            let test_run = "Testing...";
            let test_w = measure_action_btn_width(
                d2d,
                &["Save & Test Gemini", "Save & Test OpenAI", "Save & Test Router", test_run],
                11.5,
                5.5,
            )
            .max(166.0);
            if draw_action_btn(
                d2d,
                hits,
                "set_ai_save_test",
                Rect::new(rx, y, test_w, 26.0),
                &state.act_ai_save_test,
                None,
                test_idle,
                test_run,
                true,
                input,
            ) && state.act_ai_save_test.try_start(input.now_ms, 25_000)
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
                state.router_msg = tr_s(
                    "Saving key and testing connection...",
                    "Menyimpan kunci dan menguji koneksi...",
                )
                .to_string();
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
            y += 26.0;

            if !state.router_msg.is_empty() {
                y += 8.0;
                let is_good = state.router_msg.contains("✓") || state.router_msg.contains("OK");
                let msg_a = state.act_ai_save_test.result_alpha(input.now_ms);
                let msg_col = if is_good {
                    Color::rgb(134, 211, 174).with_alpha(msg_a)
                } else {
                    Color::rgb(226, 184, 114).with_alpha(msg_a)
                };
                d2d.draw_text(
                    &state.router_msg,
                    Rect::new(rx, y, rw, (msg_extra - 8.0).max(16.0)),
                    &TextStyle::default()
                        .size(10.5)
                        .color(msg_col)
                        .line_height(15.0),
                );
            }
            y = card_top + card_h + GROUP_GAP;

            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, card_top, w, card_h),
                CARD_RADIUS,
                state,
                &["ai_api_key", "ai_gemini", "ai_openai", "ai_router"],
                input.now_ms,
            );

            // ── Desktop Control Card ────────────────────────────────────────
            y = group_label(d2d, inner.x, y, w, tr_s("Desktop Control", "Kontrol Desktop"));
            let engine_top = y;
            let fd_desc = tr_s(
                "Lightweight model to pick screen items faster; leave blank for auto.",
                "Model ringan untuk pilih elemen layar; kosongkan untuk otomatis.",
            );
            let fd_desc_st = TextStyle::default().size(10.5).color(TEXT_MUTED).line_height(14.5);
            let (_, fd_desc_h) = d2d.measure_text(fd_desc, rw, &fd_desc_st);
            let fd_desc_h = fd_desc_h.ceil().max(15.0);
            let fd_row_h = 8.0 + 17.0 + 3.0 + fd_desc_h + 8.0 + 26.0 + 12.0;
            let engine_h = ROW_H_DETAIL * 6.0 + fd_row_h;
            draw_card_box(d2d, Rect::new(inner.x, engine_top, w, engine_h));

            // Row 1: Control Mode status (plain caption text, no button-like pill)
            let mode_status = if settings.dive_mode {
                tr_s("Active: Direct Click", "Aktif: Klik Langsung")
            } else {
                tr_s("Active: Adaptive", "Aktif: Adaptif")
            };
            let status_w = 148.0;
            d2d.draw_text(
                tr_s("Control Mode", "Mode Kontrol"),
                Rect::new(rx, y + 8.0, (rw - status_w - 8.0).max(100.0), 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(TEXT_PRIMARY)
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                mode_status,
                Rect::new(rx + rw - status_w, y + 8.0, status_w, 17.0),
                &TextStyle::default()
                    .size(11.0)
                    .medium()
                    .color(TEXT_SECONDARY)
                    .right()
                    .vcenter()
                    .ellipsis(),
            );
            let mode_sub = if settings.dive_mode {
                tr_s(
                    "Clicks with your real cursor and shows a short status beside it.",
                    "Klik langsung pakai kursor asli dengan status singkat di dekatnya.",
                )
            } else {
                tr_s(
                    "Clicks with your cursor, or draws guide arrows when asked.",
                    "Klik pakai kursor asli, atau beri panah panduan saat diminta.",
                )
            };
            d2d.draw_text(
                mode_sub,
                Rect::new(rx, y + 26.0, rw, 16.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED)
                    .vcenter()
                    .ellipsis(),
            );
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 2: Action Permission (dedicated security row moved from Save bar)
            let perm_seg_w = 152.0;
            let perm_tw = (rw - perm_seg_w - 12.0).max(120.0);
            d2d.draw_text(
                tr_s("Action Permission", "Izin Aksi Asisten"),
                Rect::new(rx, y + 8.0, perm_tw, 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(TEXT_PRIMARY)
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                tr_s(
                    "Risky actions always ask. Manual also asks to open or search.",
                    "Aksi berisiko selalu minta izin. Manual juga saat buka/cari.",
                ),
                Rect::new(rx, y + 26.0, perm_tw, 16.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED)
                    .vcenter()
                    .ellipsis(),
            );
            if let Some(mode) = draw_segmented(
                d2d,
                hits,
                "set_ai_access",
                Rect::new(rx + rw - perm_seg_w, y + 13.0, perm_seg_w, 26.0),
                &[("auto", "Auto"), ("manual", "Manual")],
                &settings.dn_ai_access_mode,
                None,
                input,
            ) {
                patch_str(store, ui, "dnAiAccessMode", &mode);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 3: Direct Click Mode (Dive)
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_dive_mode",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Direct Click Mode (Dive)", "Mode Klik Langsung (Dive)"),
                Some(tr_s(
                    "Clicks immediately without long popups or spoken replies.",
                    "Langsung klik tanpa popup panjang atau balasan suara.",
                )),
                settings.dive_mode,
                false,
                input,
            ) {
                patch_bool(store, ui, "diveMode", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 4: Automatic Screen Capture
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_screen_stream",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Automatic Screen Capture", "Tangkap Layar Otomatis"),
                Some(tr_s(
                    "Keeps the current screen ready during a task so it runs faster.",
                    "Siapkan gambar layar selama tugas berjalan supaya lebih cepat.",
                )),
                settings.ai_screen_stream_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiScreenStreamEnabled", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 5: Private Window Mode
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_private_win",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Private Window Mode", "Mode Privat Layar"),
                Some(tr_s(
                    "AI only sees the active window, other windows are masked.",
                    "AI hanya melihat jendela aktif, jendela lain disamarkan.",
                )),
                settings.ai_private_window_mode,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiPrivateWindowMode", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 6: Start Steps Immediately
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ai_stream_acts",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Start Steps Immediately", "Jalankan Langkah Lebih Cepat"),
                Some(tr_s(
                    "Runs the first step before the full plan finishes generating.",
                    "Mulai langkah pertama sebelum semua perintah selesai dibuat.",
                )),
                settings.ai_streaming_actions,
                false,
                input,
            ) {
                patch_bool(store, ui, "aiStreamingActions", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            // Row 7: Fast Button-Picker Model (Optional)
            d2d.draw_text(
                tr_s(
                    "Fast Button-Picker Model (Optional)",
                    "Model Cepat Pemilih Tombol (Opsional)",
                ),
                Rect::new(rx, y + 8.0, rw, 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(TEXT_PRIMARY)
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                fd_desc,
                Rect::new(rx, y + 28.0, rw, fd_desc_h),
                &fd_desc_st,
            );
            let fd_inp_y = y + 28.0 + fd_desc_h + 8.0;
            let fd_btn_w = 68.0;
            let fd_inp_r = Rect::new(rx, fd_inp_y, (rw - fd_btn_w - 8.0).max(120.0), 26.0);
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
                Rect::new(fd_inp_r.right() + 8.0, fd_inp_y, fd_btn_w, 26.0),
                "Save",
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
                CARD_RADIUS,
                state,
                &[
                    "ai_access_mode",
                    "dive_mode",
                    "ai_control_mode",
                    "ai_screen_stream",
                    "ai_private_window",
                    "ai_streaming_actions",
                    "ai_fast_decider",
                ],
                input.now_ms,
            );
            y = engine_top + engine_h + GROUP_GAP;

            // ── Dexter-1 0.8B Screen Pointer Card ───────────────────────────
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

            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s(
                    "Dexter-1 0.8B · Screen Pointer",
                    "Dexter-1 0.8B · Penunjuk Layar",
                ),
            );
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

            let badge_w = (w - 60.0).max(160.0);
            let (bg_col, bd_col, txt_col, badge_title, badge_sub) = if !gpu_detected {
                (
                    Color::white(0.045),
                    Color::white(0.10),
                    TEXT_PRIMARY,
                    tr_s("Checking GPU...", "Memeriksa GPU...").to_string(),
                    tr_s(
                        "Checking graphics card capacity for local Dexter-1.",
                        "Memeriksa kapasitas kartu grafis untuk Dexter-1 lokal.",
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
                        tr_s(
                            "Recommended for local Dexter-1 0.8B.",
                            "Direkomendasikan untuk Dexter-1 0.8B lokal.",
                        )
                        .to_string(),
                    )
                } else {
                    (
                        Color::rgba(56, 189, 248, 0.11),
                        Color::rgba(56, 189, 248, 0.30),
                        Color::rgb(125, 211, 252),
                        title,
                        tr_s(
                            "Suitable for local Dexter-1 0.8B.",
                            "Memadai untuk Dexter-1 0.8B lokal.",
                        )
                        .to_string(),
                    )
                }
            } else {
                let vram_gb = gpu.vram_mb as f32 / 1024.0;
                let title = format!("{} · {:.1} GB", gpu.gpu_name, vram_gb);
                let reason = if gpu.reason.trim().is_empty() {
                    tr_s(
                        "GPU cannot run local Dexter — cloud screen reading stays active.",
                        "Kartu grafis belum cukup untuk Dexter lokal — layanan cloud tetap aktif.",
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
            let badge_sub_st = TextStyle::default().size(10.0).color(TEXT_MUTED).line_height(13.5);
            let (_, badge_sub_h) = d2d.measure_text(&badge_sub, (badge_w - 20.0).max(100.0), &badge_sub_st);
            let badge_sub_h = badge_sub_h.ceil().max(14.0);
            let badge_h = 6.0 + 15.0 + 2.0 + badge_sub_h + 6.0;
            let header_block_h = 12.0 + badge_h + 10.0;

            let dex_msg_st = TextStyle::default().size(10.2).line_height(14.5);
            let msg_extra_h = if dex_msg_line.is_empty() {
                0.0
            } else {
                let (_, mh) = d2d.measure_text(&dex_msg_line, rw, &dex_msg_st);
                8.0 + mh.ceil().max(15.0)
            };

            let dex_install_note = tr_s(
                "Model files downloaded — click once to install GPU support and activate.",
                "File model sudah ada — klik sekali untuk install komponen GPU dan aktifkan.",
            );
            let dex_install_note_st = TextStyle::default()
                .size(10.5)
                .color(Color::rgb(252, 211, 77))
                .line_height(14.5);
            let (_, dex_install_note_h) = d2d.measure_text(dex_install_note, rw, &dex_install_note_st);
            let dex_install_note_h = dex_install_note_h.ceil().max(16.0);
            let stack_helper = rw < 380.0;

            let body_h = if !gpu_detected {
                22.0
            } else if suitable {
                if state.dexter_dl_active {
                    44.0
                } else if installed && runtime_ok {
                    30.0 + ROW_H_SINGLE * 2.0 + 8.0 + 26.0
                } else if installed {
                    dex_install_note_h + 8.0 + 28.0
                } else if stack_helper {
                    28.0 + 6.0 + 16.0
                } else {
                    28.0
                }
            } else {
                let unavail_h = if stack_helper { 26.0 + 6.0 + 16.0 + 10.0 } else { 36.0 };
                let remote_h = if state.dexter_show_remote { 32.0 + 34.0 + 40.0 + 26.0 } else { 0.0 };
                unavail_h + 34.0 + remote_h
            };
            let dex_card_h = header_block_h + body_h + msg_extra_h + 12.0;
            draw_card_box(d2d, Rect::new(inner.x, dex_top, w, dex_card_h));

            let ref_r = Rect::new(inner.x + w - 36.0, y + 12.0 + (badge_h - 24.0) * 0.5, 24.0, 24.0);
            if draw_action_icon_btn(
                d2d,
                hits,
                "set_dexter_refresh",
                ref_r,
                &state.act_dexter_refresh,
                IconId::Refresh,
                13.0,
                Color::white(0.70),
                Color::white(0.08),
                Some(tr_s("Re-check GPU & Dexter status", "Periksa ulang GPU & status Dexter")),
                input,
            ) && state.act_dexter_refresh.try_start(input.now_ms, 15_000)
            {
                state.dexter_status_loaded = false;
                state.dexter_status.gpu.gpu_name.clear();
                state.dexter_probe_msg.clear();
            }

            let badge_r = Rect::new(rx, y + 12.0, badge_w, badge_h);
            d2d.fill_rounded_rect(badge_r, 8.0, bg_col);
            d2d.stroke_rounded_rect(badge_r, 8.0, 1.0, bd_col);
            d2d.draw_text(
                &badge_title,
                Rect::new(badge_r.x + 10.0, badge_r.y + 6.0, badge_r.w - 20.0, 15.0),
                &TextStyle::default().size(11.0).semibold().color(txt_col).vcenter().ellipsis(),
            );
            d2d.draw_text(
                &badge_sub,
                Rect::new(badge_r.x + 10.0, badge_r.y + 23.0, badge_r.w - 20.0, badge_sub_h),
                &badge_sub_st,
            );
            y += header_block_h;

            if !gpu_detected {
                d2d.draw_text(
                    tr_s(
                        "Cloud screen reading remains available while checking.",
                        "Pembacaan layar cloud tetap aktif selama pemeriksaan.",
                    ),
                    Rect::new(rx, y, rw, 20.0),
                    &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
                );
                y += 22.0;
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
                        Rect::new(rx, y, (rw - 118.0).max(120.0), 17.0),
                        &TextStyle::default().size(11.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
                    );
                    d2d.draw_text(
                        &mb_txt,
                        Rect::new(rx + rw - 110.0, y, 110.0, 17.0),
                        &TextStyle::default().size(10.0).color(Color::rgb(125, 211, 252)).right().vcenter(),
                    );
                    let bar_r = Rect::new(rx, y + 24.0, rw - 80.0, 6.0);
                    d2d.fill_rounded_rect(bar_r, 3.0, Color::white(0.10));
                    let fill_w = (bar_r.w * state.dexter_dl_pct.clamp(0.02, 1.0)).max(6.0);
                    d2d.fill_rounded_rect(Rect::new(bar_r.x, bar_r.y, fill_w, bar_r.h), 3.0, Color::rgb(56, 189, 248));
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_dexter_cancel_dl",
                        Rect::new(rx + rw - 70.0, y + 16.0, 70.0, 22.0),
                        "Cancel",
                        false,
                        None,
                        input,
                    ) {
                        dexter.cancel_download();
                    }
                    y += 44.0;
                } else if installed && runtime_ok {
                    let (dot_col, state_lbl) = if srv_live {
                        (Color::rgb(52, 211, 153), tr_s("Server Active · Ready", "Server Aktif · Siap Pakai"))
                    } else if srv_starting {
                        (Color::rgb(245, 158, 11), tr_s("Starting GPU Server...", "Menyalakan Server GPU..."))
                    } else {
                        (TEXT_MUTED, tr_s("Installed · Server Stopped", "Terpasang · Server Mati"))
                    };
                    let size_lbl = format!(
                        "{} ({:.0} MB)",
                        state_lbl,
                        state.dexter_status.model_size_mb
                    );
                    let ss_idle = if srv_live { "Stop Server" } else { "Start Server" };
                    let ss_run = if srv_live { "Stopping..." } else { "Starting..." };
                    let ss_w = measure_action_btn_width(
                        d2d,
                        &["Start Server", "Stop Server", "Starting...", "Stopping..."],
                        11.5,
                        5.5,
                    )
                    .max(106.0);
                    let uninst_w = 82.0;
                    d2d.draw_text(
                        &size_lbl,
                        Rect::new(rx, y, (rw - ss_w - uninst_w - 14.0).max(96.0), 24.0),
                        &TextStyle::default().size(10.8).medium().color(dot_col).vcenter().ellipsis(),
                    );
                    let action_btn_r = Rect::new(rx + rw - uninst_w - 6.0 - ss_w, y, ss_w, 24.0);
                    if srv_starting && !srv_live && !state.act_dexter_start_stop.is_running() {
                        let _ = state.act_dexter_start_stop.try_start(input.now_ms, 35_000);
                    }
                    if draw_action_btn(
                        d2d,
                        hits,
                        "set_dexter_start_stop",
                        action_btn_r,
                        &state.act_dexter_start_stop,
                        None,
                        ss_idle,
                        ss_run,
                        false,
                        input,
                    ) && state.act_dexter_start_stop.try_start(input.now_ms, 35_000)
                    {
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        let url_val = settings.dexter_server_url.clone();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        if srv_live {
                            state.dexter_probe_msg = tr_s(
                                "Stopping local Dexter server...",
                                "Menghentikan server Dexter lokal...",
                            )
                            .to_string();
                            let stopped_msg = tr_s(
                                "Local Dexter server stopped.",
                                "Server Dexter lokal dihentikan.",
                            )
                            .to_string();
                            rt.spawn_blocking(move || {
                                dex_c.stop_local_server();
                                let mut snap = dex_c.snapshot_status(&url_val, &key_val);
                                snap.server_reachable = false;
                                snap.server_starting = false;
                                snap.status_msg = stopped_msg;
                                u_c.send(UiEvent::DexterStatusUpdated(snap));
                            });
                        } else {
                            state.dexter_status.server_starting = true;
                            state.dexter_last_poll_ms = input.now_ms;
                            state.dexter_probe_msg = tr_s(
                                "Starting local Dexter server...",
                                "Menyalakan server Dexter lokal...",
                            )
                            .to_string();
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
                        Rect::new(rx + rw - uninst_w, y, uninst_w, 24.0),
                        "Uninstall",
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
                        Rect::new(inner.x, y, w, ROW_H_SINGLE),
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
                                let _ = state.act_dexter_start_stop.try_start(input.now_ms, 35_000);
                                state.dexter_probe_msg = tr_s(
                                    "Starting local Dexter server...",
                                    "Menyalakan server Dexter lokal...",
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
                            let _ = state.act_dexter_start_stop.try_start(input.now_ms, 15_000);
                            rt.spawn_blocking(move || {
                                dex_c.stop_local_server();
                                let mut snap = dex_c.snapshot_status(&url_val, &key_val);
                                snap.server_reachable = false;
                                snap.server_starting = false;
                                u_c.send(UiEvent::DexterStatusUpdated(snap));
                            });
                        }
                    }
                    y += ROW_H_SINGLE;
                    if let Some(v) = grouped_toggle_row(
                        d2d,
                        hits,
                        "set_dexter_auto",
                        Rect::new(inner.x, y, w, ROW_H_SINGLE),
                        tr_s("Start local server automatically", "Nyalakan server lokal otomatis"),
                        None,
                        settings.dexter_auto_start,
                        false,
                        input,
                    ) {
                        patch_bool(store, ui, "dexterAutoStart", v);
                    }
                    y += ROW_H_SINGLE + 8.0;
                    d2d.draw_text(
                        "Server URL",
                        Rect::new(rx, y, 74.0, 26.0),
                        &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
                    );
                    let probe_w = measure_action_btn_width(d2d, &["Test Conn", "Testing..."], 11.5, 5.5).max(102.0);
                    let url_r = Rect::new(rx + 78.0, y, (rw - 78.0 - probe_w - 8.0).max(110.0), 26.0);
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
                    let test_clicked = draw_action_btn(
                        d2d,
                        hits,
                        "set_dexter_probe",
                        Rect::new(url_r.right() + 8.0, y, probe_w, 26.0),
                        &state.act_dexter_probe,
                        None,
                        "Test Conn",
                        "Testing...",
                        false,
                        input,
                    );
                    if (url_act.submitted || test_clicked)
                        && state.act_dexter_probe.try_start(input.now_ms, 15_000)
                    {
                        let url_val = state.dexter_url_inp.text.trim().to_string();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        patch_str(store, ui, "dexterServerUrl", &url_val);
                        let _ = store.write_dexter_api_key(Some(ui), &key_val);
                        state.dexter_probe_msg = tr_s("Testing Dexter connection...", "Menguji koneksi Dexter...").to_string();
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        rt.spawn_blocking(move || {
                            let snap = dex_c.probe_and_snapshot(&url_val, &key_val);
                            u_c.send(UiEvent::DexterStatusUpdated(snap));
                        });
                    }
                    y += 26.0;
                } else if installed {
                    d2d.draw_text(
                        dex_install_note,
                        Rect::new(rx, y, rw, dex_install_note_h),
                        &dex_install_note_st,
                    );
                    let btn_y = y + dex_install_note_h + 8.0;
                    if draw_primary_btn(
                        d2d,
                        hits,
                        "set_dexter_setup_rt",
                        Rect::new(rx, btn_y, 214.0, 28.0),
                        tr_s("Install GPU Support & Activate", "Install GPU & Aktifkan"),
                        input,
                    ) {
                        state.dexter_dl_active = true;
                        state.dexter_dl_stage = tr_s("Preparing GPU components...", "Menyiapkan komponen GPU...").to_string();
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
                        Rect::new(rx + rw - 88.0, btn_y + 1.0, 88.0, 26.0),
                        "Uninstall",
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
                    y += dex_install_note_h + 8.0 + 28.0;
                } else {
                    if draw_primary_btn(
                        d2d,
                        hits,
                        "set_dexter_dl",
                        Rect::new(rx, y, 196.0, 28.0),
                        "Install Dexter-1 0.8B",
                        input,
                    ) {
                        state.dexter_dl_active = true;
                        state.dexter_dl_stage = tr_s("Preparing install...", "Menyiapkan pemasangan...").to_string();
                        state.dexter_dl_pct = 0.0;
                        state.dexter_dl_mb = 0.0;
                        state.dexter_dl_total_mb = 1600.0;
                        state.dexter_dl_msg.clear();
                        dexter.start_download(ui.clone(), rt);
                    }
                    let dl_hint = tr_s("Downloads model and GPU server", "Mengunduh model dan server GPU");
                    if stack_helper {
                        d2d.draw_text(
                            dl_hint,
                            Rect::new(rx, y + 34.0, rw, 16.0),
                            &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
                        );
                        y += 50.0;
                    } else {
                        d2d.draw_text(
                            dl_hint,
                            Rect::new(rx + 206.0, y, (rw - 206.0).max(80.0), 28.0),
                            &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
                        );
                        y += 28.0;
                    }
                }
            } else {
                let dis_r = Rect::new(rx, y, 184.0, 26.0);
                d2d.fill_rounded_rect(dis_r, 13.0, Color::white(0.05));
                d2d.stroke_rounded_rect(dis_r, 13.0, 1.0, Color::white(0.08));
                d2d.draw_text(
                    tr_s("Local Install Unavailable", "Install Lokal Nonaktif"),
                    dis_r.inset(8.0, 0.0),
                    &TextStyle::default().size(10.4).medium().color(TEXT_DISABLED).center().vcenter().ellipsis(),
                );
                let cloud_hint = tr_s("Cloud screen reading stays active.", "Pembacaan layar cloud tetap aktif.");
                if stack_helper {
                    d2d.draw_text(
                        cloud_hint,
                        Rect::new(rx, y + 32.0, rw, 16.0),
                        &TextStyle::default().size(10.2).color(TEXT_MUTED).vcenter().ellipsis(),
                    );
                    y += 58.0;
                } else {
                    d2d.draw_text(
                        cloud_hint,
                        Rect::new(dis_r.right() + 10.0, y, (rw - 194.0).max(80.0), 26.0),
                        &TextStyle::default().size(10.2).color(TEXT_MUTED).vcenter().ellipsis(),
                    );
                    y += 36.0;
                }

                let col_r = Rect::new(rx, y, rw, 30.0);
                let col_h = hits.register("set_dexter_remote_toggle", col_r, CursorKind::Pointer, None, input);
                d2d.fill_rounded_rect(col_r, 8.0, Color::white(if col_h.hovered { 0.06 } else { 0.035 }));
                d2d.draw_icon(
                    if state.dexter_show_remote { IconId::ChevronDown } else { IconId::ChevronRight },
                    Rect::new(col_r.x + 10.0, col_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.68),
                    1.8,
                    1.0,
                );
                d2d.draw_text(
                    "Remote Server (RunPod / LAN)",
                    Rect::new(col_r.x + 26.0, col_r.y, col_r.w - 34.0, col_r.h),
                    &TextStyle::default().size(11.0).medium().color(TEXT_PRIMARY).vcenter(),
                );
                if col_h.clicked {
                    state.dexter_show_remote = !state.dexter_show_remote;
                }
                y += 34.0;

                if state.dexter_show_remote {
                    d2d.draw_text(
                        "Server URL",
                        Rect::new(rx, y, 76.0, 26.0),
                        &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
                    );
                    state.dexter_url_inp.draw(
                        d2d,
                        hits,
                        "set_dexter_remote_url",
                        Rect::new(rx + 80.0, y, (rw - 80.0).max(120.0), 26.0),
                        "ws://host:8765/ws",
                        false,
                        None,
                        input,
                    );
                    y += 32.0;
                    d2d.draw_text(
                        "API Key",
                        Rect::new(rx, y, 76.0, 26.0),
                        &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
                    );
                    state.dexter_key_inp.draw(
                        d2d,
                        hits,
                        "set_dexter_remote_key",
                        Rect::new(rx + 80.0, y, (rw - 80.0).max(120.0), 26.0),
                        tr_s("Access key (optional)", "Kunci akses (opsional)"),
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
                        tr_s("Enable Dexter-1 (Remote)", "Aktifkan Dexter-1 (Remote)"),
                        None,
                        settings.dexter_enabled,
                        false,
                        input,
                    ) {
                        patch_bool(store, ui, "dexterEnabled", v);
                    }
                    y += 40.0;
                    let rprobe_w = measure_action_btn_width(
                        d2d,
                        &["Save & Test Connection", "Testing..."],
                        11.5,
                        5.5,
                    )
                    .max(176.0);
                    if draw_action_btn(
                        d2d,
                        hits,
                        "set_dexter_remote_probe",
                        Rect::new(rx, y, rprobe_w, 26.0),
                        &state.act_dexter_probe,
                        None,
                        "Save & Test Connection",
                        "Testing...",
                        false,
                        input,
                    ) && state.act_dexter_probe.try_start(input.now_ms, 15_000)
                    {
                        let url_val = state.dexter_url_inp.text.trim().to_string();
                        let key_val = state.dexter_key_inp.text.trim().to_string();
                        patch_str(store, ui, "dexterServerUrl", &url_val);
                        let _ = store.write_dexter_api_key(Some(ui), &key_val);
                        state.dexter_probe_msg = tr_s("Testing remote Dexter...", "Menguji Dexter jarak jauh...").to_string();
                        let dex_c = Arc::clone(dexter);
                        let u_c = ui.clone();
                        rt.spawn_blocking(move || {
                            let snap = dex_c.probe_and_snapshot(&url_val, &key_val);
                            u_c.send(UiEvent::DexterStatusUpdated(snap));
                        });
                    }
                    y += 26.0;
                }
            }

            if !dex_msg_line.is_empty() {
                let is_ok = dex_msg_line.contains("siap")
                    || dex_msg_line.contains("ready")
                    || dex_msg_line.contains("OK")
                    || dex_msg_line.contains("✓")
                    || dex_msg_line.contains("terhubung");
                let msg_a = state
                    .act_dexter_probe
                    .result_alpha(input.now_ms)
                    .min(state.act_dexter_start_stop.result_alpha(input.now_ms));
                let col = if is_ok {
                    Color::rgb(110, 231, 183).with_alpha(msg_a)
                } else {
                    Color::rgb(252, 211, 77).with_alpha(msg_a)
                };
                d2d.draw_text(
                    &dex_msg_line,
                    Rect::new(rx, y + 8.0, rw, (msg_extra_h - 8.0).max(15.0)),
                    &TextStyle::default().size(10.2).color(col).line_height(14.5),
                );
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, dex_top, w, dex_card_h),
                CARD_RADIUS,
                state,
                &["dexter", "dexter_gpu", "dexter_remote"],
                input.now_ms,
            );
            y = dex_top + dex_card_h + GROUP_GAP;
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

            let rx = inner.x + CARD_PAD_X;
            let rw = w - CARD_PAD_X * 2.0;

            // ── 1. Conversation ─────────────────────────────────────────────
            y = group_label(d2d, inner.x, y, w, tr_s("Conversation", "Percakapan"));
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
            let mode_desc = tr_s(
                "Local runs on this PC; Live Voice connects directly to Gemini or OpenAI.",
                "Lokal berjalan di PC ini; Live Voice terhubung langsung ke Gemini/OpenAI.",
            );
            let mode_desc_st = TextStyle::default().size(10.5).color(TEXT_MUTED).line_height(14.5);
            let (_, mode_desc_h) = d2d.measure_text(mode_desc, rw, &mode_desc_st);
            let mode_desc_h = mode_desc_h.ceil().max(15.0);
            let mode_row_h = 10.0 + 26.0 + 6.0 + mode_desc_h + 10.0;
            let rt_base_h = mode_row_h + ROW_H_DETAIL;
            let rt_card_h = if is_duplex {
                rt_base_h + 46.0 + 34.0 + 34.0 + 34.0 + rt_dd_h + ROW_H_DETAIL * 2.0 + 4.0
            } else {
                rt_base_h
            };
            draw_card_box(d2d, Rect::new(inner.x, rt_top, w, rt_card_h));

            let eng_seg_w = (rw - 128.0).clamp(228.0, 290.0);
            d2d.draw_text(
                tr_s("Conversation Mode", "Mode Percakapan"),
                Rect::new(rx, y + 10.0, (rw - eng_seg_w - 8.0).max(96.0), 26.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            if let Some(eng) = draw_segmented(
                d2d,
                hits,
                "set_live_voice_eng",
                Rect::new(rx + rw - eng_seg_w, y + 10.0, eng_seg_w, 26.0),
                &[
                    ("local", tr_s("Local (Whisper)", "Lokal (Whisper)")),
                    ("realtime_duplex", "Live Voice"),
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
            d2d.draw_text(
                mode_desc,
                Rect::new(rx, y + 42.0, rw, mode_desc_h),
                &mode_desc_st,
            );
            y += mode_row_h;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_rt_barge_in",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Interrupt When You Speak", "Potong Suara Saat Bicara"),
                Some(tr_s(
                    "Stops the assistant mid-sentence when you start talking.",
                    "Menghentikan suara asisten begitu kamu mulai berbicara.",
                )),
                settings.realtime_barge_in,
                false,
                input,
            ) {
                patch_bool(store, ui, "realtimeBargeIn", v);
            }
            y += ROW_H_DETAIL;

            if is_duplex {
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                let prov_seg_w = (rw - 92.0).clamp(196.0, 260.0);
                d2d.draw_text(
                    tr_s("Service", "Layanan"),
                    Rect::new(rx, y + 10.0, (rw - prov_seg_w - 8.0).max(64.0), 26.0),
                    &TextStyle::default().size(11.5).medium().color(TEXT_PRIMARY).vcenter(),
                );
                if let Some(prov) = draw_segmented(
                    d2d,
                    hits,
                    "set_rt_provider",
                    Rect::new(rx + rw - prov_seg_w, y + 10.0, prov_seg_w, 26.0),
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

                // Cached API Key readiness status (plain text, zero decryption per frame)
                let key_ready = if is_gemini_rt {
                    !state.gemini_key_inp.text.trim().is_empty()
                        || !settings.dn_gemini_key_sealed.is_empty()
                        || !settings.dn_gemini_key.is_empty()
                } else {
                    !state.openai_key_inp.text.trim().is_empty()
                        || !settings.dn_openai_key_sealed.is_empty()
                        || !settings.dn_openai_key.is_empty()
                };
                let key_txt = if key_ready {
                    if is_gemini_rt {
                        tr_s("Gemini API Key is ready.", "API Key Gemini sudah siap.")
                    } else {
                        tr_s("OpenAI API Key is ready.", "API Key OpenAI sudah siap.")
                    }
                } else if is_gemini_rt {
                    tr_s("Gemini API Key is not set yet.", "API Key Gemini belum diatur.")
                } else {
                    tr_s("OpenAI API Key is not set yet.", "API Key OpenAI belum diatur.")
                };
                d2d.draw_text(
                    key_txt,
                    Rect::new(rx, y + 2.0, (rw - 114.0).max(120.0), 24.0),
                    &TextStyle::default()
                        .size(10.5)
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
                    Rect::new(rx + rw - 104.0, y + 2.0, 104.0, 24.0),
                    tr_s("Set API Key", "Atur API Key"),
                    false,
                    None,
                    input,
                ) {
                    state.section = SettingsSection::Assistant;
                    state.ai_provider_tab = if is_gemini_rt { 0 } else { 1 };
                    state.search_highlight_key = Some("ai_api_key".to_string());
                    state.search_highlight_until_ms = input.now_ms + 1_500;
                    state.pending_scroll_y = Some(0.22 * state.measured_h[sec_index(SettingsSection::Assistant)]);
                    state.realtime_voice_dropdown_open = false;
                }
                y += 34.0;

                d2d.draw_text(
                    "Model",
                    Rect::new(rx, y, 54.0, 26.0),
                    &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter(),
                );
                let rm_btn_w = 66.0;
                let rm_r = Rect::new(rx + 56.0, y, (rw - 56.0 - rm_btn_w - 8.0).max(120.0), 26.0);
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
                    "Save",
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

                d2d.draw_text(
                    tr_s("Voice", "Suara"),
                    Rect::new(rx, y, 54.0, 26.0),
                    &TextStyle::default().size(11.0).color(TEXT_SECONDARY).vcenter(),
                );
                let vdd_r = Rect::new(rx + 56.0, y, (rw - 56.0).max(140.0), 26.0);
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
                    &TextStyle::default().size(11.2).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
                );
                d2d.draw_icon(
                    IconId::ChevronDown,
                    Rect::new(vdd_r.right() - 20.0, vdd_r.center_y() - 5.5, 11.0, 11.0),
                    Color::white(0.65),
                    1.8,
                    1.0,
                );
                if vdd_h.clicked {
                    state.realtime_voice_dropdown_open = !state.realtime_voice_dropdown_open;
                }
                y += 34.0;

                if state.realtime_voice_dropdown_open {
                    let panel_r = Rect::new(rx + 56.0, y, (rw - 56.0).max(140.0), rt_voices.len() as f32 * 26.0 + 6.0);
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
                                .color(Color::white(if sel { 0.96 } else { 0.80 }))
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

                y += 4.0;
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_rt_hybrid_router",
                    Rect::new(inner.x, y, w, ROW_H_DETAIL),
                    tr_s("Run Actions via Main AI (Hybrid)", "Jalankan Aksi Lewat AI Utama (Hybrid)"),
                    Some(tr_s(
                        "Live API handles speech; desktop actions use your main SelaBar AI.",
                        "Live API hanya untuk suara; aksi desktop pakai AI utama SelaBar.",
                    )),
                    settings.realtime_use_router_executor,
                    false,
                    input,
                ) {
                    patch_bool(store, ui, "realtimeUseRouterExecutor", v);
                }
                y += ROW_H_DETAIL;
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_rt_send_screen",
                    Rect::new(inner.x, y, w, ROW_H_DETAIL),
                    tr_s("Share Screen Periodically", "Kirim Tampilan Layar Berkala"),
                    Some(tr_s(
                        "Only applies while Hybrid is off.",
                        "Hanya berlaku saat Hybrid dimatikan.",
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
                CARD_RADIUS,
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
            y = rt_top + rt_card_h + GROUP_GAP;

            // ── 2. Voice Replies (TTS + Primary Voice + Local Neural TTS + Chime) ──
            y = group_label(d2d, inner.x, y, w, tr_s("Voice Replies", "Suara Balasan"));
            let tts_top = y;
            let tts_detail = format!(
                "{}: {}",
                tr_s("Active voice", "Suara aktif"),
                localize_voice_label(&voice_mgr.active_voice_label(), is_id)
            );

            let all_voices = voice_mgr.voice_infos();
            let mut voice_opts: Vec<(String, String, String, &str, bool)> =
                Vec::with_capacity(all_voices.len() + 1);
            voice_opts.push((
                "auto".to_string(),
                "Auto (Gadis Neural)".to_string(),
                "Auto (Neural)".to_string(),
                "Auto",
                true,
            ));
            for v in all_voices.iter().filter(|v| v.is_edge_neural()) {
                voice_opts.push((
                    v.id.clone(),
                    format!("{} ({})", v.name, v.language),
                    v.name.clone(),
                    tr_s("Online · Fallback", "Online · Cadangan"),
                    true,
                ));
            }
            for v in all_voices.iter().filter(|v| v.is_local_neural()) {
                voice_opts.push((
                    v.id.clone(),
                    format!("{} ({})", v.name, v.language),
                    v.name.clone(),
                    tr_s("Local", "Lokal"),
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

            let local_cnt = all_voices.iter().filter(|v| v.is_local_neural()).count();
            let has_id_voice = voice_mgr.has_indonesian_voice();
            let voice_dd_open = state.voice_dropdown_open;
            let dd_item_h = 30.0_f32;
            let dd_panel_h = 10.0 + (voice_opts.len() as f32) * dd_item_h;
            let dd_block_h = if voice_dd_open { dd_panel_h + 8.0 } else { 0.0 };
            let lt_path_h = if state.local_tts_path_open { 36.0 } else { 0.0 };
            let lt_msg_st = TextStyle::default()
                .size(10.2)
                .color(Color::rgb(125, 211, 252))
                .line_height(14.5);
            let lt_msg_h = if state.local_tts_msg.is_empty() {
                0.0
            } else {
                let (_, mh) = d2d.measure_text(&state.local_tts_msg, rw, &lt_msg_st);
                4.0 + mh.ceil().max(15.0) + 6.0
            };
            let tts_act_h = 44.0;
            let tts_card_h = ROW_H_DETAIL * 4.0 + dd_block_h + lt_path_h + lt_msg_h + tts_act_h;
            draw_card_box(d2d, Rect::new(inner.x, tts_top, w, tts_card_h));

            // Row 1: Spoken Replies (TTS)
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_tts_en",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Spoken Replies", "Balasan Suara"),
                Some(&tts_detail),
                settings.dn_voice_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "dnVoiceEnabled", v);
            }
            y += ROW_H_DETAIL;

            // Row 2: Primary Voice inline dropdown
            let dd_row_r = Rect::new(inner.x, y, w, ROW_H_DETAIL);
            d2d.draw_line(rx, dd_row_r.y, rx + rw, dd_row_r.y, 1.0, Color::white(0.06));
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
            let dd_box_w = 160.0_f32;
            let dd_text_w = (rw - dd_box_w - 12.0).max(90.0);
            d2d.draw_text(
                tr_s("Primary Voice", "Suara Utama"),
                Rect::new(rx, dd_row_r.y + 8.0, dd_text_w, 17.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(TEXT_PRIMARY)
                    .vcenter()
                    .ellipsis(),
            );
            d2d.draw_text(
                tr_s(
                    "Switches to offline voice if disconnected.",
                    "Otomatis ke suara offline tanpa internet.",
                ),
                Rect::new(rx, dd_row_r.y + 26.0, dd_text_w, 16.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED)
                    .vcenter()
                    .ellipsis(),
            );
            let dd_btn = Rect::new(
                rx + rw - dd_box_w,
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
                    .color(TEXT_PRIMARY)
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
            y += ROW_H_DETAIL;

            if voice_dd_open {
                let panel = Rect::new(rx, y + 2.0, rw, dd_panel_h);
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

                    let badge_w = 104.0_f32;
                    let lbl_x = opt_r.x + 25.0;
                    let lbl_w = (opt_r.w - 25.0 - badge_w - 10.0).max(80.0);
                    d2d.draw_text(
                        opt_label,
                        Rect::new(lbl_x, opt_r.y, lbl_w, opt_r.h),
                        &TextStyle::default()
                            .size(11.2)
                            .medium()
                            .color(Color::white(if selected { 0.98 } else { 0.80 }))
                            .vcenter()
                            .ellipsis(),
                    );
                    d2d.draw_text(
                        badge,
                        Rect::new(opt_r.right() - badge_w - 6.0, opt_r.y, badge_w, opt_r.h),
                        &TextStyle::default()
                            .size(9.8)
                            .medium()
                            .color(if *is_neural { TEXT_SECONDARY } else { TEXT_MUTED })
                            .right()
                            .vcenter()
                            .ellipsis(),
                    );

                    if oh.clicked {
                        voice_mgr.set_voice_preference(opt_id);
                        patch_str(store, ui, "ttsVoice", opt_id);
                        state.voice_dropdown_open = false;
                    }
                }
                y += dd_block_h;
            }

            // Row 3: Local Voice Models (moved from Integrations, unified with Scan TTS)
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            let has_custom_dir = !state.local_tts_dir_inp.text.trim().is_empty();
            let dir_short = std::path::Path::new(state.local_tts_dir_inp.text.trim())
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(state.local_tts_dir_inp.text.trim());
            let lt_sub = if has_custom_dir && !dir_short.is_empty() {
                if is_id {
                    format!("{} model terdeteksi · {}", local_cnt, dir_short)
                } else if local_cnt == 1 {
                    format!("1 model found · {}", dir_short)
                } else {
                    format!("{} models found · {}", local_cnt, dir_short)
                }
            } else if is_id {
                format!("{} model lokal (Supertonic / Kokoro / Piper)", local_cnt)
            } else if local_cnt == 1 {
                "1 local model (Supertonic / Kokoro / Piper)".to_string()
            } else {
                format!("{} local models (Supertonic / Kokoro / Piper)", local_cnt)
            };
            let lt_scan_w = measure_action_btn_width(d2d, &["Scan", "Scanning"], 11.5, 5.5).max(88.0);
            let btn_scan_r = Rect::new(rx + rw - lt_scan_w, y + 14.0, lt_scan_w, 24.0);
            let btn_path_r = Rect::new(btn_scan_r.x - 30.0, y + 14.0, 24.0, 24.0);
            let lt_lbl_w = (btn_path_r.x - rx - 8.0).max(90.0);

            d2d.draw_text(
                tr_s("Local Voice Models", "Model Suara Lokal"),
                Rect::new(rx, y + 8.0, lt_lbl_w, 17.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            let lt_sub_shown = if state.act_local_tts_scan.is_running() {
                tr_s("Scanning local voice models...", "Memindai model suara lokal...")
            } else {
                lt_sub.as_str()
            };
            d2d.draw_text(
                lt_sub_shown,
                Rect::new(rx, y + 26.0, lt_lbl_w, 16.0),
                &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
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
                Color::white(if state.local_tts_path_open { 0.96 } else { 0.72 }),
                Color::white(0.15),
                Some(tr_s("Custom local voice folder", "Atur folder model suara lokal")),
                input,
            ) {
                state.local_tts_path_open = !state.local_tts_path_open;
            }
            if draw_action_btn(
                d2d,
                hits,
                "set_lt_rescan",
                btn_scan_r,
                &state.act_local_tts_scan,
                Some(IconId::Search),
                "Scan",
                "Scanning",
                false,
                input,
            ) && state.act_local_tts_scan.try_start(input.now_ms, 15_000)
            {
                state.local_tts_msg = tr_s("Scanning local voice models...", "Memindai model suara lokal...").to_string();
                let dir = state.local_tts_dir_inp.text.trim().to_string();
                let vm = Arc::clone(voice_mgr);
                let u = ui.clone();
                let id_lang = is_id;
                rt.spawn_blocking(move || {
                    crate::voice::local_tts::set_custom_tts_dir(&dir);
                    let count = vm.rescan_local_tts();
                    let msg = if id_lang {
                        format!("Scan selesai: {} model suara lokal ditemukan.", count)
                    } else {
                        format!("Scan complete: {} local voice models found.", count)
                    };
                    u.send(UiEvent::LocalTtsRescanned { count, message: msg });
                });
            }
            y += ROW_H_DETAIL;

            if state.local_tts_path_open {
                let save_r = Rect::new(rx + rw - 62.0, y + 6.0, 62.0, 24.0);
                let brw_r = Rect::new(save_r.x - 28.0, y + 6.0, 24.0, 24.0);
                let inp_w = (brw_r.x - rx - 6.0).max(80.0);
                let inp_act = state.local_tts_dir_inp.draw(
                    d2d,
                    hits,
                    "set_lt_dir",
                    Rect::new(rx, y + 6.0, inp_w, 24.0),
                    tr_s("Custom folder path (C:\\...)", "Folder model tambahan (C:\\...)"),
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
                    Some("Browse"),
                    input,
                ) {
                    let owner = ui.get_hwnd();
                    let u = ui.clone();
                    let title = tr_s("Select Local Voice Models Folder", "Pilih Folder Model Suara Lokal");
                    std::thread::spawn(move || {
                        if let Some(dir) = system::pick_folder_dialog(owner, title) {
                            u.send(UiEvent::LocalTtsDirPicked(dir));
                        }
                    });
                }
                if (draw_pill_btn(
                    d2d,
                    hits,
                    "set_lt_save",
                    save_r,
                    "Save",
                    false,
                    Some(accent),
                    input,
                ) || inp_act.submitted)
                    && state.act_local_tts_scan.try_start(input.now_ms, 15_000)
                {
                    let dir = state.local_tts_dir_inp.text.trim().to_string();
                    patch_str(store, ui, "localTtsDir", &dir);
                    state.local_tts_msg = tr_s("Scanning folder...", "Memindai folder...").to_string();
                    let vm = Arc::clone(voice_mgr);
                    let u = ui.clone();
                    let id_lang = is_id;
                    rt.spawn_blocking(move || {
                        crate::voice::local_tts::set_custom_tts_dir(&dir);
                        let count = vm.rescan_local_tts();
                        let msg = if id_lang {
                            format!("Folder disimpan: {} model suara lokal ditemukan.", count)
                        } else {
                            format!("Folder saved: {} local voice models found.", count)
                        };
                        u.send(UiEvent::LocalTtsRescanned { count, message: msg });
                    });
                }
                y += lt_path_h;
            }
            if !state.local_tts_msg.is_empty() {
                let msg_a = state.act_local_tts_scan.result_alpha(input.now_ms);
                d2d.draw_text(
                    &state.local_tts_msg,
                    Rect::new(rx, y + 4.0, rw, (lt_msg_h - 10.0).max(15.0)),
                    &TextStyle::default()
                        .size(10.2)
                        .color(Color::rgb(125, 211, 252).with_alpha(msg_a))
                        .line_height(14.5),
                );
                y += lt_msg_h;
            }

            // Row 4: Completion Sound
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_ex_ai",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Completion Sound", "Bunyi Notifikasi Selesai"),
                Some(tr_s(
                    "Plays a short chime when an AI task or reminder finishes.",
                    "Bunyikan nada singkat saat tugas AI atau pengingat selesai.",
                )),
                settings.dn_extras_ai,
                false,
                input,
            ) {
                patch_bool(store, ui, "dnExtrasAi", v);
            }
            y += ROW_H_DETAIL;

            // Row 5: Test Voice action row (animated speaker while audio plays; click again stops)
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            let speaking_now = voice_mgr.is_speaking();
            let tv_lbl = if speaking_now { "Stop" } else { "Test Voice" };
            let tv_w = measure_action_btn_width(d2d, &["Test Voice", "Stop"], 12.5, 6.0).max(106.0);
            let tv_r = Rect::new(rx, y + 10.0, tv_w, 24.0);
            let tv_h = hits.register("set_test_tts", tv_r, CursorKind::Pointer, None, input);
            let (tv_hov, tv_prs) = hits.step_btn_motion("set_test_tts", tv_h.hovered, tv_h.down, input.dt);
            let tv_draw = scale_rect_center(tv_r, 1.0 - 0.03 * tv_prs);
            let tv_bg = if speaking_now {
                Color::rgba(52, 211, 153, 0.16 + 0.08 * tv_hov)
            } else {
                Color::white(0.05 + 0.05 * tv_hov)
            };
            let tv_bd = if speaking_now {
                Color::rgba(52, 211, 153, 0.40)
            } else {
                Color::white(0.08 + 0.06 * tv_hov)
            };
            let tv_fg = if speaking_now {
                Color::rgb(110, 231, 183)
            } else {
                Color::white(0.70 + 0.22 * tv_hov)
            };
            d2d.fill_rounded_rect(tv_draw, 12.0, tv_bg);
            d2d.stroke_rounded_rect(tv_draw, 12.0, 1.0, tv_bd);
            let tv_st = TextStyle::default().size(11.0).medium().color(tv_fg).vcenter().nowrap();
            let (tv_tw, _) = d2d.measure_text(tv_lbl, tv_draw.w - 24.0, &tv_st);
            let tv_content_w = 12.5 + 6.0 + tv_tw;
            let tv_sx = tv_draw.center_x() - tv_content_w * 0.5;
            d2d.draw_animated_speaker(
                Rect::new(tv_sx, tv_draw.center_y() - 6.25, 12.5, 12.5),
                tv_fg,
                input.now_ms,
                speaking_now,
                hits.animations_enabled(),
            );
            d2d.draw_text(
                tv_lbl,
                Rect::new(tv_sx + 18.5, tv_draw.y, (tv_draw.right() - (tv_sx + 18.5) - 6.0).max(0.0), tv_draw.h),
                &tv_st,
            );
            if tv_h.clicked {
                if speaking_now {
                    voice_mgr.stop_speech();
                    state.voice_test_speaking = false;
                } else {
                    state.voice_test_speaking = true;
                    let vm = Arc::clone(voice_mgr);
                    let phrase = tr_s(
                        "Hello! SelaBar voice is ready to help today!",
                        "Halo! Suara SelaBar sudah siap membantu hari ini!",
                    );
                    rt.spawn_blocking(move || {
                        let _ = vm.test_speak(phrase);
                    });
                }
            }
            if !has_id_voice
                && draw_pill_btn(
                    d2d,
                    hits,
                    "set_install_id_voice",
                    Rect::new(tv_r.right() + 8.0, y + 10.0, 160.0, 24.0),
                    tr_s("Install Offline Voice", "Install Suara Offline"),
                    false,
                    Some(Color::rgb(251, 191, 36)),
                    input,
                )
            {
                system::open_url_async("ms-settings:regionlanguage");
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, tts_top, w, tts_card_h),
                CARD_RADIUS,
                state,
                &["tts_enabled", "primary_voice", "local_tts"],
                input.now_ms,
            );
            y = tts_top + tts_card_h + GROUP_GAP;

            // ── 3. Microphone ───────────────────────────────────────────────
            y = group_label(d2d, inner.x, y, w, tr_s("Microphone", "Mikrofon"));
            let mic_top = y;
            let mic_btn_w = 138.0_f32;
            let mic_tw = (rw - mic_btn_w - 12.0).max(90.0);
            let mic_elapsed_ms = if state.mic_testing {
                input.now_ms.saturating_sub(state.mic_test_started_ms)
            } else {
                0
            };
            let mic_processing = state.mic_testing && mic_elapsed_ms >= 4_500;
            let mic_sub_txt = if state.mic_testing {
                if mic_processing {
                    tr_s("Processing speech...", "Memproses suara...")
                } else {
                    tr_s(
                        "Speak normally to check your microphone.",
                        "Bicara seperti biasa untuk menguji mikrofon.",
                    )
                }
            } else if !state.mic_test_msg.is_empty() {
                state.mic_test_msg.as_str()
            } else {
                tr_s(
                    "Records 5 seconds to check your mic.",
                    "Rekam 5 detik untuk menguji mikrofon.",
                )
            };
            let mic_sub_st = TextStyle::default().size(10.5).line_height(14.5);
            let (_, mic_sub_h) = d2d.measure_text(mic_sub_txt, mic_tw, &mic_sub_st);
            let mic_sub_h = mic_sub_h.ceil().max(16.0);
            let mic_row2_h = (8.0 + 17.0 + 2.0 + mic_sub_h + 10.0).max(ROW_H_DETAIL);
            let mic_card_h = ROW_H_DETAIL + mic_row2_h;
            draw_card_box(d2d, Rect::new(inner.x, mic_top, w, mic_card_h));

            // Row 1: Noise Filter
            let ns_seg_w = 184.0_f32;
            let ns_tw = (rw - ns_seg_w - 12.0).max(90.0);
            d2d.draw_text(
                tr_s("Noise Filter", "Filter Bising Mikrofon"),
                Rect::new(rx, y + 8.0, ns_tw, 17.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            d2d.draw_text(
                tr_s(
                    "Reduces fan and background hum.",
                    "Redam suara kipas dan latar belakang.",
                ),
                Rect::new(rx, y + 26.0, ns_tw, 16.0),
                &TextStyle::default().size(10.5).color(TEXT_MUTED).vcenter().ellipsis(),
            );
            if let Some(ns) = draw_segmented(
                d2d,
                hits,
                "set_mic_noise_supp",
                Rect::new(rx + rw - ns_seg_w, y + 13.0, ns_seg_w, 26.0),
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
            y += ROW_H_DETAIL;

            // Row 2: Test Mic (lit mic + real live RMS spectrum + countdown -> processing spinner -> transcript)
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Test Mic",
                Rect::new(rx, y + 8.0, mic_tw, 17.0),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            let mic_res_alpha = if !state.mic_testing && state.mic_test_finished_ms > 0 {
                let el = input.now_ms.saturating_sub(state.mic_test_finished_ms);
                (el as f32 / crate::ui::widgets::ACTION_RESULT_FADE_MS as f32).clamp(0.08, 1.0)
            } else {
                1.0
            };
            let mic_sub_col = if state.mic_testing || state.mic_test_msg.is_empty() {
                TEXT_MUTED
            } else {
                TEXT_SECONDARY.with_alpha(TEXT_SECONDARY.a * mic_res_alpha)
            };
            d2d.draw_text(
                mic_sub_txt,
                Rect::new(rx, y + 27.0, mic_tw, mic_sub_h),
                &TextStyle::default().size(10.5).color(mic_sub_col).line_height(14.5),
            );

            let mic_btn_r = Rect::new(
                rx + rw - mic_btn_w,
                y + (mic_row2_h - 26.0) * 0.5,
                mic_btn_w,
                26.0,
            );
            let mic_h = hits.register(
                "set_test_mic",
                mic_btn_r,
                if state.mic_testing { CursorKind::Arrow } else { CursorKind::Pointer },
                None,
                input,
            );
            let (mic_hov, mic_prs) = hits.step_btn_motion(
                "set_test_mic",
                mic_h.hovered && !state.mic_testing,
                mic_h.down && !state.mic_testing,
                input.dt,
            );
            let mic_draw = scale_rect_center(mic_btn_r, 1.0 - 0.03 * mic_prs);
            let em = Color::rgb(52, 211, 153);
            if state.mic_testing && !mic_processing {
                // Recording state: glowing mic + live 5-bar real RMS spectrum + countdown
                d2d.fill_rounded_rect(mic_draw, 13.0, em.with_alpha(0.15));
                d2d.stroke_rounded_rect(mic_draw, 13.0, 1.0, em.with_alpha(0.45));
                d2d.draw_icon(
                    IconId::Mic,
                    Rect::new(mic_draw.x + 10.0, mic_draw.center_y() - 6.0, 12.0, 12.0),
                    em,
                    1.95,
                    1.0,
                );
                draw_mic_spectrum(
                    d2d,
                    Rect::new(mic_draw.x + 28.0, mic_draw.center_y() - 7.0, 56.0, 14.0),
                    &state.mic_test_rms,
                    true,
                    em,
                );
                let rem = ((4_500u64.saturating_sub(mic_elapsed_ms)) as f32 / 1000.0).max(0.1);
                let cd_txt = format!("{:.1}s", rem);
                d2d.draw_text(
                    &cd_txt,
                    Rect::new(mic_draw.right() - 42.0, mic_draw.y, 34.0, mic_draw.h),
                    &TextStyle::default()
                        .size(10.5)
                        .semibold()
                        .color(Color::rgb(110, 231, 183))
                        .right()
                        .vcenter()
                        .nowrap(),
                );
            } else if mic_processing {
                // Transcribing state: spinner + Processing
                d2d.fill_rounded_rect(mic_draw, 13.0, Color::white(0.09));
                d2d.stroke_rounded_rect(mic_draw, 13.0, 1.0, Color::white(0.16));
                let proc_lbl = "Processing";
                let proc_st = TextStyle::default().size(11.0).medium().color(Color::white(0.88)).vcenter().nowrap();
                let (ptw, _) = d2d.measure_text(proc_lbl, mic_draw.w - 26.0, &proc_st);
                let sx = mic_draw.center_x() - (11.5 + 5.5 + ptw) * 0.5;
                d2d.draw_spinner(
                    sx + 5.75,
                    mic_draw.center_y(),
                    5.0,
                    1.65,
                    Color::white(0.88),
                    input.now_ms,
                    hits.animations_enabled(),
                );
                d2d.draw_text(
                    proc_lbl,
                    Rect::new(sx + 17.0, mic_draw.y, (mic_draw.right() - (sx + 17.0) - 6.0).max(0.0), mic_draw.h),
                    &proc_st,
                );
            } else {
                // Idle state: Mic icon + "Test Mic"
                d2d.fill_rounded_rect(mic_draw, 13.0, Color::white(0.05 + 0.05 * mic_hov));
                d2d.stroke_rounded_rect(mic_draw, 13.0, 1.0, Color::white(0.08 + 0.06 * mic_hov));
                let fg = Color::white(0.70 + 0.22 * mic_hov);
                let lbl = "Test Mic";
                let st = TextStyle::default().size(11.0).medium().color(fg).vcenter().nowrap();
                let (tw, _) = d2d.measure_text(lbl, mic_draw.w - 24.0, &st);
                let sx = mic_draw.center_x() - (12.0 + 5.5 + tw) * 0.5;
                d2d.draw_icon(
                    IconId::Mic,
                    Rect::new(sx, mic_draw.center_y() - 6.0, 12.0, 12.0),
                    fg,
                    1.85,
                    1.0,
                );
                d2d.draw_text(
                    lbl,
                    Rect::new(sx + 17.5, mic_draw.y, (mic_draw.right() - (sx + 17.5) - 6.0).max(0.0), mic_draw.h),
                    &st,
                );
            }
            if mic_h.clicked && !state.mic_testing {
                if !whisper::is_available() {
                    state.mic_test_msg = tr_s(
                        "Whisper model not installed — download CPU or CUDA below.",
                        "Model Whisper belum terpasang — download CPU atau CUDA di bawah.",
                    )
                    .to_string();
                    state.mic_test_finished_ms = input.now_ms;
                } else {
                    state.mic_testing = true;
                    state.mic_test_started_ms = input.now_ms;
                    state.mic_test_rms = [0.0; 5];
                    state.mic_test_raw_rms = [0.0; 5];
                    state.mic_test_msg.clear();
                    voice_mgr.run_mic_test(rt, ui.clone());
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, mic_top, w, mic_card_h),
                CARD_RADIUS,
                state,
                &["noise_suppression", "mic_test"],
                input.now_ms,
            );
            y = mic_top + mic_card_h + GROUP_GAP;

            // ── 4. Speech Model (Whisper STT) ───────────────────────────────
            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s("Speech Model", "Model Suara"),
            );
            let stt_top = y;
            let stt_detail = if let Some(lbl) = state.whisper_backend_lbl.as_deref() {
                format!("{} ({})", tr_s("Ready on this PC", "Siap di PC ini"), lbl)
            } else {
                tr_s(
                    "Not installed yet — download CPU or CUDA below.",
                    "Belum terpasang — download versi CPU atau CUDA di bawah.",
                )
                .to_string()
            };
            let dl_active = state.whisper_dl_active || voice_mgr.downloader.is_downloading();
            let has_gpu = downloader::has_nvidia_gpu();
            let has_model = state.whisper_has_model;
            let cpu_installed = state.whisper_cpu_ok;
            let cuda_installed = state.whisper_cuda_ok;
            let hint_txt = if let Some(active_lbl) = state.whisper_backend_lbl.as_deref() {
                if has_gpu {
                    format!(
                        "{}: {} · {}",
                        tr_s("Installed", "Terpasang"),
                        active_lbl,
                        tr_s("NVIDIA GPU detected", "GPU NVIDIA terdeteksi")
                    )
                } else {
                    format!("{}: {}", tr_s("Installed", "Terpasang"), active_lbl)
                }
            } else if has_gpu {
                tr_s(
                    "NVIDIA GPU detected — CUDA is faster, CPU is a smaller download.",
                    "GPU NVIDIA terdeteksi — CUDA lebih cepat, CPU lebih hemat unduhan.",
                )
                .to_string()
            } else {
                tr_s(
                    "Choose CPU (~190 MB, all PCs) or CUDA (~882 MB, NVIDIA GPU).",
                    "Pilih CPU (~190 MB, semua PC) atau CUDA (~882 MB, GPU NVIDIA).",
                )
                .to_string()
            };
            let stt_hint_st = TextStyle::default().size(10.5).color(TEXT_MUTED).line_height(14.5);
            let (_, stt_hint_h) = d2d.measure_text(&hint_txt, rw, &stt_hint_st);
            let stt_hint_h = stt_hint_h.ceil().max(16.0);
            let stt_msg_st = TextStyle::default().size(10.5).line_height(14.5);
            let dl_msg_h = if !dl_active && !state.whisper_dl_msg.is_empty() {
                let (_, mh) = d2d.measure_text(&state.whisper_dl_msg, rw, &stt_msg_st);
                8.0 + mh.ceil().max(16.0)
            } else {
                0.0
            };
            let action_area_h = if dl_active { 38.0 } else { 26.0 };
            let dl_body_h = 10.0 + stt_hint_h + 10.0 + action_area_h + dl_msg_h + 12.0;
            let stt_card_h = ROW_H_DETAIL + dl_body_h;
            draw_card_box(d2d, Rect::new(inner.x, stt_top, w, stt_card_h));

            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_stt_en",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s(
                    "Offline Speech Recognition (Whisper)",
                    "Pengenalan Suara Offline (Whisper)",
                ),
                Some(&stt_detail),
                settings.dn_stt_enabled,
                false,
                input,
            ) {
                patch_bool(store, ui, "dnSttEnabled", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));

            d2d.draw_text(
                &hint_txt,
                Rect::new(rx, y + 10.0, rw, stt_hint_h),
                &stt_hint_st,
            );
            let stt_act_y = y + 10.0 + stt_hint_h + 10.0;

            if dl_active {
                let stage_txt = if state.whisper_dl_stage.is_empty() {
                    tr_s("Downloading speech model...", "Mengunduh model suara...").to_string()
                } else if state.whisper_dl_total_mb > 0.1 {
                    format!(
                        "{}  ({:.1} / {:.1} MB · {}%)",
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
                    Rect::new(rx, stt_act_y, rw - 74.0, 16.0),
                    &TextStyle::default()
                        .size(11.0)
                        .medium()
                        .color(TEXT_PRIMARY)
                        .vcenter()
                        .ellipsis(),
                );
                let bar_r = Rect::new(rx, stt_act_y + 22.0, rw - 76.0, 6.0);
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
                    Rect::new(rx + rw - 64.0, stt_act_y + 4.0, 64.0, 24.0),
                    "Cancel",
                    false,
                    Some(Color::rgb(248, 113, 113)),
                    input,
                ) {
                    voice_mgr.downloader.cancel();
                    state.whisper_dl_stage = tr_s("Cancelling download...", "Membatalkan unduhan...").to_string();
                }
            } else {
                let btn_w = (rw - 10.0) * 0.5;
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
                    Rect::new(rx, stt_act_y, btn_w, 26.0),
                    cpu_lbl,
                    cpu_installed,
                    None,
                    input,
                ) && !cpu_installed
                {
                    state.whisper_dl_active = true;
                    state.whisper_dl_stage = tr_s("Preparing CPU download...", "Menyiapkan unduhan CPU...").to_string();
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
                    Rect::new(rx + btn_w + 10.0, stt_act_y, btn_w, 26.0),
                    cuda_lbl,
                    cuda_installed,
                    None,
                    input,
                ) && !cuda_installed
                {
                    state.whisper_dl_active = true;
                    state.whisper_dl_stage = tr_s("Preparing CUDA download...", "Menyiapkan unduhan CUDA...").to_string();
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
                        Rect::new(rx, stt_act_y + 34.0, rw, (dl_msg_h - 8.0).max(16.0)),
                        &TextStyle::default()
                            .size(10.5)
                            .color(if is_ok {
                                Color::rgb(52, 211, 153)
                            } else {
                                Color::rgb(251, 191, 36)
                            })
                            .line_height(14.5),
                    );
                }
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, stt_top, w, stt_card_h),
                CARD_RADIUS,
                state,
                &["whisper"],
                input.now_ms,
            );
            y = stt_top + stt_card_h + GROUP_GAP;

            // ── 5. Global Shortcuts ─────────────────────────────────────────
            y = group_label(d2d, inner.x, y, w, "Global Shortcuts");
            let hk_top = y;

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
                            state.hotkey_err = if is_id {
                                format!("Pintasan {} sudah dipakai aksi lain.", combo)
                            } else {
                                format!("Shortcut {} is already assigned.", combo)
                            };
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
                format!(
                    "{}: {}",
                    tr_s("Shortcut conflict", "Bentrok pintasan"),
                    hotkey_failures.join(", ")
                )
            } else {
                String::new()
            };
            let hk_rows: [(&str, &str); 5] = [
                ("Live Voice", settings.hotkey_voice.as_str()),
                ("Dictate to Cursor", settings.hotkey_dictate.as_str()),
                ("Ask AI", settings.hotkey_ask.as_str()),
                ("Chat AI", settings.hotkey_chat.as_str()),
                (tr_s("Send Screen to AI", "Kirim Layar ke AI"), settings.hotkey_screen_ai.as_str()),
            ];
            let err_h = if err_text.is_empty() { 0.0 } else { 22.0 };
            let hk_h = hk_rows.len() as f32 * 38.0 + 40.0 + err_h;
            draw_card_box(d2d, Rect::new(inner.x, hk_top, w, hk_h));

            for (idx, (lbl, val)) in hk_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, 38.0);
                if idx > 0 {
                    d2d.draw_line(rx, row_r.y, rx + rw, row_r.y, 1.0, Color::white(0.06));
                }
                d2d.draw_text(
                    lbl,
                    Rect::new(rx, row_r.y, (rw - 134.0).max(80.0), row_r.h),
                    &TextStyle::default()
                        .size(12.0)
                        .medium()
                        .color(TEXT_PRIMARY)
                        .vcenter()
                        .ellipsis(),
                );
                let is_rec = state.recording_hotkey == Some(idx);
                let pill_lbl = if is_rec {
                    tr_s("Press keys...", "Tekan tombol...")
                } else {
                    *val
                };
                let pill_r = Rect::new(rx + rw - 122.0, row_r.y + 7.0, 122.0, 24.0);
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
                y += 38.0;
            }

            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            let reset_w = 104.0;
            d2d.draw_text(
                tr_s(
                    "Click a shortcut, then press keys. Esc cancels.",
                    "Klik pintasan lalu tekan tombol baru. Esc untuk batal.",
                ),
                Rect::new(rx, y, (rw - reset_w - 8.0).max(80.0), 40.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED)
                    .vcenter()
                    .ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_hk_reset",
                Rect::new(rx + rw - reset_w, y + 8.0, reset_w, 24.0),
                "Reset",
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
            y += 40.0;

            if !err_text.is_empty() {
                d2d.draw_text(
                    &err_text,
                    Rect::new(rx, y, rw, 18.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(Color::rgb(255, 69, 58))
                        .ellipsis(),
                );
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, hk_top, w, hk_h),
                CARD_RADIUS,
                state,
                &["hotkeys"],
                input.now_ms,
            );
            y = hk_top + hk_h + GROUP_GAP;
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

            let rx = inner.x + CARD_PAD_X;
            let rw = w - CARD_PAD_X * 2.0;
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

            // 1. Clickable Brand Tiles (OpenBot & Google Calendar)
            let ob_online = state.openbot_online == Some(true);
            let bot_cnt = if !state.ob_workspace_agents.is_empty() {
                state.ob_workspace_agents.len()
            } else {
                state.openbot_agents.len()
            };
            let gc_connected = settings.gcal_enabled && !settings.gcal_needs_login;

            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s("Connected Apps", "Aplikasi Terhubung"),
            );
            let tiles_top = y;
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
                Some(
                    tr_s(
                        "Open OpenBot Desktop & MCP settings",
                        "Buka pengaturan OpenBot Desktop & MCP",
                    )
                    .to_string(),
                ),
                input,
            );
            let gc_th = hits.register(
                "set_integ_tile_gcal",
                gc_tile_r,
                CursorKind::Pointer,
                Some(
                    tr_s(
                        "Open Google Calendar settings",
                        "Buka pengaturan Google Calendar",
                    )
                    .to_string(),
                ),
                input,
            );

            let ob_sub = if ob_online && bot_cnt > 0 {
                if is_id {
                    format!("Terhubung · {} bot", bot_cnt)
                } else if bot_cnt == 1 {
                    "Connected · 1 bot".to_string()
                } else {
                    format!("Connected · {} bots", bot_cnt)
                }
            } else if ob_online {
                tr_s("Connected ✓", "Terhubung ✓").to_string()
            } else if settings.openbot_enabled {
                tr_s("Enabled · Click to set up", "Aktif · Klik untuk atur").to_string()
            } else {
                tr_s("Not connected", "Belum terhubung").to_string()
            };
            let ob_dot = if ob_online {
                Color::rgb(52, 211, 153)
            } else if settings.openbot_enabled {
                Color::rgb(251, 191, 36)
            } else {
                Color::white(0.36)
            };

            let gc_sub = if gc_connected {
                let acct = settings.gcal_account_email.trim();
                if acct.is_empty() {
                    tr_s("Connected ✓", "Terhubung ✓").to_string()
                } else {
                    acct.to_string()
                }
            } else if settings.gcal_needs_login {
                tr_s("Sign in again", "Perlu login ulang").to_string()
            } else {
                tr_s("Not connected", "Belum terhubung").to_string()
            };
            let gc_dot = if gc_connected {
                Color::rgb(52, 211, 153)
            } else if settings.gcal_needs_login {
                Color::rgb(251, 191, 36)
            } else {
                Color::white(0.36)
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
                    CARD_RADIUS,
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
                    CARD_RADIUS,
                    if sel { 1.35 } else { 1.0 },
                    if sel {
                        Color::white(0.36)
                    } else if hov {
                        Color::white(0.16)
                    } else {
                        Color::white(0.07)
                    },
                );

                let badge_r = Rect::new(tr_r.x + CARD_PAD_X, tr_r.center_y() - 19.0, 38.0, 38.0);
                d2d.fill_rounded_rect(badge_r, 10.0, Color::white(0.065));
                d2d.stroke_rounded_rect(badge_r, 10.0, 1.0, Color::white(0.10));
                d2d.draw_icon(icon, badge_r.inset(8.0, 8.0), Color::white(1.0), 1.8, 1.0);

                let tx = badge_r.right() + 10.0;
                let tw = (tr_r.right() - 26.0 - tx).max(40.0);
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
                d2d.fill_circle(tx + 3.5, tr_r.y + 45.0, 3.0, dot_col);
                d2d.draw_text(
                    &sub,
                    Rect::new(tx + 10.0, tr_r.y + 36.0, (tw - 10.0).max(20.0), 18.0),
                    &TextStyle::default()
                        .size(10.5)
                        .color(if sel || hov { TEXT_SECONDARY } else { TEXT_MUTED })
                        .vcenter()
                        .ellipsis(),
                );
                d2d.draw_icon(
                    if sel {
                        IconId::ChevronDown
                    } else {
                        IconId::ChevronRight
                    },
                    Rect::new(tr_r.right() - 20.0, tr_r.center_y() - 6.0, 12.0, 12.0),
                    Color::white(if sel { 0.85 } else { 0.50 }),
                    1.9,
                    1.0,
                );
            }
            draw_highlight_frame(d2d, ob_tile_r, CARD_RADIUS, state, &["openbot", "bridge_server"], input.now_ms);
            draw_highlight_frame(d2d, gc_tile_r, CARD_RADIUS, state, &["google_calendar"], input.now_ms);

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
            y = tiles_top + tile_h + GROUP_GAP;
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

            // 1a. OpenBot & 2-Way MCP Card (expanded on click)
            if state.selected_integration == Some(IntegrationPanel::OpenBot) {
                y = group_label(
                    d2d,
                    inner.x,
                    y,
                    w,
                    tr_s("OpenBot Desktop (2-Way & Active Bots)", "OpenBot Desktop (2-Arah & Bot Aktif)"),
                );

                let has_bots = !state.ob_workspace_agents.is_empty() || !state.openbot_agents.is_empty();
                let bots_h = if has_bots { 54.0 } else { 0.0 };
                let show_copy_box = !state.ob_mcp_detected || state.ob_show_mcp_copy;
                let ob_mcp_hint = tr_s(
                    "OpenBot -> MCP Servers -> HTTP -> paste URL and Header.",
                    "OpenBot -> MCP Servers -> HTTP -> tempel URL dan Header.",
                );
                let ob_mcp_hint_st = TextStyle::default().size(10.0).color(TEXT_MUTED).line_height(14.0);
                let (_, ob_hint_h) = d2d.measure_text(ob_mcp_hint, rw, &ob_mcp_hint_st);
                let ob_hint_h = ob_hint_h.ceil().max(15.0);
                let mcp_box_h = if show_copy_box {
                    36.0 + 30.0 + 30.0 + ob_hint_h + 10.0
                } else {
                    36.0
                };
                let adv_h = if state.ob_show_advanced { 216.0 } else { 0.0 };
                let shown_ob_msg = if !state.openbot_msg.is_empty() {
                    state.openbot_msg.clone()
                } else {
                    state.bridge_msg.clone()
                };
                let ob_msg_st = TextStyle::default()
                    .size(10.2)
                    .color(Color::rgb(125, 211, 252))
                    .line_height(14.5);
                let msg_h = if shown_ob_msg.is_empty() {
                    0.0
                } else {
                    let (_, mh) = d2d.measure_text(&shown_ob_msg, rw, &ob_msg_st);
                    6.0 + mh.ceil().max(15.0)
                };

                let ob_top = y;
                let ob_h = ROW_H_DETAIL * 2.0 + bots_h + mcp_box_h + 32.0 + adv_h + msg_h + 12.0;
                draw_card_box(d2d, Rect::new(inner.x, ob_top, w, ob_h));

                let row1 = Rect::new(inner.x, y, w - 38.0, ROW_H_DETAIL);
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_ob_enable",
                    row1,
                    tr_s("Connect OpenBot", "Hubungkan OpenBot"),
                    Some(if ob_online {
                        tr_s(
                            "Connected (2-way chat and local MCP active).",
                            "Tersambung (obrolan dan MCP lokal aktif otomatis).",
                        )
                    } else {
                        tr_s(
                            "Starts the local MCP server and loads your OpenBot bots.",
                            "Otomatis aktifkan MCP lokal dan baca daftar bot OpenBot.",
                        )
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
                let ref_r = Rect::new(inner.x + w - 34.0, y + 15.0, 22.0, 22.0);
                d2d.fill_rounded_rect(ref_r, 8.0, Color::white(0.06));
                if draw_action_icon_btn(
                    d2d,
                    hits,
                    "set_ob_refresh",
                    ref_r,
                    &state.act_openbot_refresh,
                    IconId::Refresh,
                    11.5,
                    Color::white(0.85),
                    Color::white(0.14),
                    Some(tr_s("Refresh OpenBot & MCP connection", "Refresh koneksi OpenBot & MCP")),
                    input,
                ) && state.act_openbot_refresh.try_start(input.now_ms, 15_000)
                {
                    state.openbot_testing = true;
                    state.openbot_msg = tr_s("Checking OpenBot & MCP status...", "Memeriksa OpenBot & status MCP...").to_string();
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
                y += ROW_H_DETAIL;

                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                if let Some(v) = grouped_toggle_row(
                    d2d,
                    hits,
                    "set_ob_route",
                    Rect::new(inner.x, y, w, ROW_H_DETAIL),
                    tr_s("Use OpenBot in Ask Mode", "Pakai OpenBot di Mode Tanya"),
                    Some(tr_s(
                        "Sends Ask queries to your primary OpenBot (falls back to SelaBar AI).",
                        "Jawab lewat bot OpenBot; kalau mati, pakai AI SelaBar.",
                    )),
                    settings.openbot_route_chat,
                    !settings.openbot_enabled,
                    input,
                ) {
                    patch_bool(store, ui, "openbotRouteChat", v);
                }
                y += ROW_H_DETAIL;

                if has_bots {
                    d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                    y += 8.0;
                    d2d.draw_text(
                        tr_s(
                            "Detected bots & channels (click to select primary Ask bot)",
                            "Bot & saluran terdeteksi (klik untuk pilih bot utama)",
                        ),
                        Rect::new(rx, y, rw, 15.0),
                        &TextStyle::default().size(10.2).color(TEXT_MUTED).ellipsis(),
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
                        let tip = if is_id {
                            format!("Pilih {} sebagai bot utama", aname)
                        } else {
                            format!("Use {} as primary Ask bot", aname)
                        };
                        let bh = hits.register(
                            format!("set_ob_ag_{}", bi),
                            chip_r,
                            CursorKind::Pointer,
                            Some(tip),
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
                                    .color(Color::white(0.80))
                                    .vcenter()
                                    .ellipsis(),
                            );
                        }
                    }
                    y += 28.0;
                }

                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                y += 8.0;
                let mcp_badge_txt = if state.ob_mcp_detected && bridge.is_running() {
                    tr_s(
                        "✓ SelaBar MCP is active and configured in OpenBot",
                        "✓ MCP SelaBar aktif dan sudah terpasang di OpenBot",
                    )
                } else if bridge.is_running() {
                    tr_s(
                        "SelaBar MCP ready — paste the URL and Header in OpenBot",
                        "MCP SelaBar siap — tempel URL dan Header ini di OpenBot",
                    )
                } else {
                    tr_s(
                        "Turn on Connect OpenBot above to start the local MCP server",
                        "Nyalakan Hubungkan OpenBot dulu di atas",
                    )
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
                        if state.ob_show_mcp_copy {
                            tr_s("Hide", "Sembunyikan")
                        } else {
                            "Copy Again"
                        },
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
                    let copy_hdr_w = measure_icon_pill_btn_width(d2d, "Copy Header", 11.0, 5.0).max(104.0);

                    let r_url = Rect::new(rx, y, rw, 26.0);
                    d2d.fill_rounded_rect(r_url, 7.0, Color::white(0.04));
                    d2d.draw_text(
                        "1. URL",
                        Rect::new(r_url.x + 8.0, r_url.y, 58.0, r_url.h),
                        &TextStyle::default().size(10.2).semibold().color(TEXT_SECONDARY).vcenter(),
                    );
                    d2d.draw_text(
                        &url_txt,
                        Rect::new(r_url.x + 68.0, r_url.y, (r_url.w - 76.0 - copy_hdr_w).max(60.0), r_url.h),
                        &TextStyle::default().size(10.5).mono().color(TEXT_PRIMARY).vcenter().ellipsis(),
                    );
                    if draw_copy_btn(
                        d2d,
                        hits,
                        "set_ob_copy_url",
                        Rect::new(r_url.right() - copy_hdr_w - 4.0, r_url.y + 3.0, copy_hdr_w, 20.0),
                        "Copy URL",
                        input,
                    ) {
                        if !settings.bridge_server_enabled {
                            patch_bool(store, ui, "bridgeServerEnabled", true);
                        }
                        if clipboard::copy_text(&url_txt) {
                            hits.mark_copied("set_ob_copy_url", input.now_ms);
                            state.openbot_msg = tr_s(
                                "MCP URL copied — paste it into OpenBot -> MCP Servers.",
                                "URL MCP disalin — tempel di OpenBot -> MCP Servers.",
                            )
                            .to_string();
                        } else {
                            state.openbot_msg = tr_s("Failed to copy URL.", "Gagal menyalin URL.").to_string();
                        }
                    }
                    y += 30.0;

                    let r_hdr = Rect::new(rx, y, rw, 26.0);
                    d2d.fill_rounded_rect(r_hdr, 7.0, Color::white(0.04));
                    d2d.draw_text(
                        "2. Header",
                        Rect::new(r_hdr.x + 8.0, r_hdr.y, 58.0, r_hdr.h),
                        &TextStyle::default().size(10.2).semibold().color(TEXT_SECONDARY).vcenter(),
                    );
                    d2d.draw_text(
                        hdr_preview,
                        Rect::new(r_hdr.x + 68.0, r_hdr.y, (r_hdr.w - 76.0 - copy_hdr_w).max(60.0), r_hdr.h),
                        &TextStyle::default().size(10.5).mono().color(TEXT_SECONDARY).vcenter().ellipsis(),
                    );
                    if draw_copy_btn(
                        d2d,
                        hits,
                        "set_ob_copy_hdr",
                        Rect::new(r_hdr.right() - copy_hdr_w - 4.0, r_hdr.y + 3.0, copy_hdr_w, 20.0),
                        "Copy Header",
                        input,
                    ) {
                        if !settings.bridge_server_enabled {
                            patch_bool(store, ui, "bridgeServerEnabled", true);
                        }
                        if clipboard::copy_text(&hdr_full) {
                            hits.mark_copied("set_ob_copy_hdr", input.now_ms);
                            state.openbot_msg = tr_s(
                                "Authorization header copied — paste it in OpenBot.",
                                "Header Authorization disalin — tempel di OpenBot.",
                            )
                            .to_string();
                        } else {
                            state.openbot_msg = tr_s("Failed to copy header.", "Gagal menyalin Header.").to_string();
                        }
                    }
                    y += 30.0;
                    d2d.draw_text(
                        ob_mcp_hint,
                        Rect::new(rx, y, rw, ob_hint_h),
                        &ob_mcp_hint_st,
                    );
                    y += ob_hint_h + 10.0;
                }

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
                        tr_s(
                            "▾ Advanced Settings (Port, Token & Secret)",
                            "▾ Pengaturan Lanjutan (Port, Token & Secret)",
                        )
                    } else {
                        tr_s(
                            "▸ Advanced Settings (Port, Token & Secret)",
                            "▸ Pengaturan Lanjutan (Port, Token & Secret)",
                        )
                    },
                    adv_r,
                    &TextStyle::default()
                        .size(10.5)
                        .medium()
                        .color(if adv_h.hovered { TEXT_PRIMARY } else { TEXT_MUTED })
                        .vcenter(),
                );
                if adv_h.clicked {
                    state.ob_show_advanced = !state.ob_show_advanced;
                }
                y += 32.0;

                if state.ob_show_advanced {
                    d2d.draw_text("OpenBot URL", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter());
                    state.openbot_url_inp.draw(d2d, hits, "set_ob_url", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "http://127.0.0.1:4800", false, None, input);
                    y += 30.0;
                    d2d.draw_text("Auth Token", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter());
                    state.openbot_token_inp.draw(
                        d2d,
                        hits,
                        "set_ob_tok",
                        Rect::new(rx + 100.0, y, rw - 100.0, 25.0),
                        tr_s("Blank = read from OpenBot automatically", "Kosong = baca dari OpenBot otomatis"),
                        true,
                        None,
                        input,
                    );
                    y += 30.0;
                    d2d.draw_text("Agent ID", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter());
                    state.openbot_agent_inp.draw(
                        d2d,
                        hits,
                        "set_ob_agent",
                        Rect::new(rx + 100.0, y, rw - 100.0, 25.0),
                        tr_s("Blank = use first bot", "Kosong = otomatis bot pertama"),
                        false,
                        None,
                        input,
                    );
                    y += 30.0;
                    d2d.draw_text(
                        tr_s("Local Port", "Port Lokal"),
                        Rect::new(rx, y, 96.0, 24.0),
                        &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
                    );
                    state.bridge_port_inp.draw(d2d, hits, "set_br_port", Rect::new(rx + 100.0, y, 100.0, 25.0), "19480", false, None, input);
                    y += 30.0;
                    d2d.draw_text("Bridge Secret", Rect::new(rx, y, 96.0, 24.0), &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter());
                    state.bridge_secret_inp.draw(d2d, hits, "set_br_sec", Rect::new(rx + 100.0, y, rw - 100.0, 25.0), "Bearer secret", true, None, input);
                    y += 34.0;

                    if draw_primary_btn(
                        d2d,
                        hits,
                        "set_ob_save_adv",
                        Rect::new(rx, y, 138.0, 25.0),
                        "Save & Restart",
                        input,
                    ) {
                        let port: u16 = state.bridge_port_inp.text.trim().parse::<u16>().unwrap_or(19480).max(1024);
                        state.bridge_port_inp.set_text(port.to_string());
                        let mut m = Map::new();
                        m.insert("openbotUrl".to_string(), Value::String(state.openbot_url_inp.text.trim().to_string()));
                        m.insert("openbotAgentId".to_string(), Value::String(state.openbot_agent_inp.text.trim().to_string()));
                        m.insert("bridgeServerPort".to_string(), Value::from(port));
                        store.patch_settings(Some(ui), m);
                        let _ = store.write_openbot_token(Some(ui), state.openbot_token_inp.text.trim());
                        let _ = store.write_bridge_secret(Some(ui), state.bridge_secret_inp.text.trim());
                        state.openbot_msg = if is_id {
                            format!("Pengaturan lanjutan tersimpan (port {}) ✓", port)
                        } else {
                            format!("Advanced settings saved (port {}) ✓", port)
                        };
                    }
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_br_regen",
                        Rect::new(rx + 146.0, y, 136.0, 24.0),
                        tr_s("Generate New Secret", "Buat Secret Baru"),
                        false,
                        None,
                        input,
                    ) {
                        let g = crate::backend::bridge_server::generate_bridge_secret();
                        state.bridge_secret_inp.set_text(&g);
                        let _ = store.write_bridge_secret(Some(ui), &g);
                        state.openbot_msg = tr_s(
                            "New secret generated — copy the Header again above.",
                            "Secret baru dibuat — salin ulang Header di atas.",
                        )
                        .to_string();
                    }
                    y += 32.0;
                }

                let shown_ob_msg_now = if !state.openbot_msg.is_empty() {
                    state.openbot_msg.as_str()
                } else {
                    state.bridge_msg.as_str()
                };
                if !shown_ob_msg_now.is_empty() {
                    let msg_a = state.act_openbot_refresh.result_alpha(input.now_ms);
                    d2d.draw_text(
                        shown_ob_msg_now,
                        Rect::new(rx, y + 6.0, rw, (msg_h - 6.0).max(15.0)),
                        &TextStyle::default()
                            .size(10.2)
                            .color(Color::rgb(125, 211, 252).with_alpha(msg_a))
                            .line_height(14.5),
                    );
                }
                draw_highlight_frame(
                    d2d,
                    Rect::new(inner.x, ob_top, w, ob_h),
                    CARD_RADIUS,
                    state,
                    &["openbot", "bridge_server"],
                    input.now_ms,
                );
                y = ob_top + ob_h + GROUP_GAP;
            }

            // 1b. Google Calendar (expanded on click)
            if state.selected_integration == Some(IntegrationPanel::GoogleCalendar) {
                y = group_label(
                    d2d,
                    inner.x,
                    y,
                    w,
                    tr_s("Google Calendar (2-Way Sync)", "Google Calendar (Sinkron 2-Arah)"),
                );
                let gc_top = y;
                let gc_link_h = if !gc_connected && !state.gcal_auth_url.is_empty() {
                    36.0
                } else {
                    0.0
                };

                // Measure Google Calendar Setup Guide dynamically (full-width hanging-indent steps + own button row)
                let guide_steps: [&str; 4] = if is_id {
                    [
                        "Aktifkan Google Calendar API (APIs & Services -> Library).",
                        "Di Google Auth Platform -> Audience: pilih External lalu klik Publish app (mode Testing memutus login tiap 7 hari).",
                        "Di Clients -> Create Client -> pilih Desktop app, tempel Client ID & Secret di atas, lalu klik Generate & Copy Link.",
                        "Jika muncul peringatan belum diverifikasi, pilih Advanced lalu lanjutkan.",
                    ]
                } else {
                    [
                        "Enable Google Calendar API (APIs & Services -> Library).",
                        "Under Google Auth Platform -> Audience: pick External and click Publish app (Testing expires every 7 days).",
                        "Under Clients -> Create Client -> choose Desktop app, paste Client ID & Secret above, then click Generate & Copy Link.",
                        "If Google shows an unverified app warning, choose Advanced to continue.",
                    ]
                };
                let guide_pad = 12.0;
                let guide_num_w = 18.0;
                let guide_step_gap = 5.0;
                let guide_btn_gap = 10.0;
                let guide_btn_h = 24.0;
                let guide_text_w = (rw - guide_pad * 2.0 - guide_num_w).max(120.0);
                let guide_step_st = TextStyle::default()
                    .size(10.2)
                    .color(TEXT_SECONDARY)
                    .line_height(14.5);
                let mut guide_step_heights = [0.0f32; 4];
                let mut guide_steps_total_h = 0.0f32;
                if state.gcal_show_guide {
                    for (si, step) in guide_steps.iter().enumerate() {
                        let (_, sh) = d2d.measure_text(step, guide_text_w, &guide_step_st);
                        let sh = sh.ceil().max(14.5);
                        guide_step_heights[si] = sh;
                        guide_steps_total_h += sh;
                        if si + 1 < guide_steps.len() {
                            guide_steps_total_h += guide_step_gap;
                        }
                    }
                }
                let guide_box_h = if state.gcal_show_guide {
                    guide_pad + guide_steps_total_h + guide_btn_gap + guide_btn_h + guide_pad
                } else {
                    0.0
                };
                let gc_guide_block_h = if state.gcal_show_guide {
                    guide_box_h + 10.0
                } else {
                    0.0
                };

                let gc_msg_st = TextStyle::default()
                    .size(10.2)
                    .color(Color::rgb(125, 211, 252))
                    .line_height(14.5);
                let gc_msg_text_h = if state.gcal_msg.is_empty() {
                    0.0
                } else {
                    let (_, mh) = d2d.measure_text(&state.gcal_msg, rw, &gc_msg_st);
                    mh.ceil().max(15.0)
                };
                let gc_msg_block_h = if state.gcal_msg.is_empty() {
                    0.0
                } else {
                    10.0 + gc_msg_text_h
                };

                // Top pad (12) + header (26) + client id (30) + client secret (32) + actions (26) + optional link + guide + msg + bottom pad (12)
                let gc_h = 12.0 + 26.0 + 30.0 + 32.0 + 26.0 + gc_link_h + gc_guide_block_h + gc_msg_block_h + 12.0;
                draw_card_box(d2d, Rect::new(inner.x, gc_top, w, gc_h));
                y += 12.0;
                let gc_dot_col = if gc_connected {
                    Color::rgb(52, 211, 153)
                } else if settings.gcal_needs_login {
                    Color::rgb(251, 191, 36)
                } else {
                    Color::white(0.36)
                };
                d2d.fill_circle(rx + 6.0, y + 9.0, 3.8, gc_dot_col);
                let gc_status_txt = if gc_connected {
                    let acct = if settings.gcal_account_email.trim().is_empty() {
                        tr_s("Google account connected", "Akun Google terhubung").to_string()
                    } else {
                        settings.gcal_account_email.trim().to_string()
                    };
                    if settings.gcal_last_sync_ms > 0 {
                        format!(
                            "{} · {}",
                            acct,
                            tr_s("2-way sync active", "Sinkron 2-arah aktif")
                        )
                    } else {
                        acct
                    }
                } else if settings.gcal_needs_login {
                    tr_s(
                        "Google session expired. Click Open in Browser to sign in again.",
                        "Sesi Google berakhir. Klik Buka di Browser untuk masuk lagi.",
                    )
                    .to_string()
                } else {
                    tr_s(
                        "Not connected — view, create, and delete events in 2-way sync.",
                        "Belum terhubung. Jadwal akan sinkron 2 arah.",
                    )
                    .to_string()
                };
                let guide_btn_w = 104.0;
                d2d.draw_text(
                    &gc_status_txt,
                    Rect::new(rx + 16.0, y, (rw - guide_btn_w - 22.0).max(100.0), 18.0),
                    &TextStyle::default()
                        .size(11.2)
                        .semibold()
                        .color(if gc_connected { TEXT_PRIMARY } else { TEXT_SECONDARY })
                        .vcenter()
                        .ellipsis(),
                );
                if draw_pill_btn(
                    d2d,
                    hits,
                    "set_gcal_guide_btn",
                    Rect::new(rx + rw - guide_btn_w, y - 1.0, guide_btn_w, 20.0),
                    "Setup Guide",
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
                    &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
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
                    &TextStyle::default().size(10.8).color(TEXT_SECONDARY).vcenter(),
                );
                state.gcal_client_secret_inp.draw(
                    d2d,
                    hits,
                    "set_gcal_csec",
                    Rect::new(rx + 92.0, y, rw - 92.0, 25.0),
                    tr_s("Optional for Desktop App (stored encrypted)", "Opsional untuk Desktop App (disimpan terenkripsi)"),
                    true,
                    None,
                    input,
                );
                y += 32.0;

                if !gc_connected {
                    let link_idle = if !state.gcal_auth_url.is_empty() {
                        tr_s("Regenerate Link", "Buat Ulang Link")
                    } else {
                        "Generate & Copy Link"
                    };
                    let link_w = measure_action_btn_width(
                        d2d,
                        &["Generate & Copy Link", "Regenerate Link", "Connecting..."],
                        11.5,
                        5.5,
                    )
                    .max(166.0);
                    let mut auto_open_req: Option<bool> = None;
                    if draw_action_btn(
                        d2d,
                        hits,
                        "set_gcal_gen_link",
                        Rect::new(rx, y, link_w, 26.0),
                        &state.act_gcal_connect,
                        None,
                        link_idle,
                        "Connecting...",
                        true,
                        input,
                    ) {
                        auto_open_req = Some(false);
                    }
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_gcal_connect",
                        Rect::new(rx + link_w + 8.0, y + 1.0, 122.0, 24.0),
                        tr_s("Open in Browser", "Buka di Browser"),
                        false,
                        None,
                        input,
                    ) && !state.act_gcal_connect.is_running()
                    {
                        auto_open_req = Some(true);
                    }
                    if let Some(auto_open) = auto_open_req {
                        let cid = state.gcal_client_id_inp.text.trim().to_string();
                        let csec = state.gcal_client_secret_inp.text.trim().to_string();
                        if cid.is_empty() {
                            state.gcal_msg = tr_s(
                                "Enter your Google OAuth Client ID first.",
                                "Masukkan Google OAuth Client ID terlebih dahulu.",
                            )
                            .to_string();
                            state.act_gcal_connect.finish_err("Missing Client ID", input.now_ms);
                        } else if state.act_gcal_connect.try_start(input.now_ms, 120_000) {
                            if let Some(prev) = state.gcal_auth_cancel.take() {
                                prev.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
                            state.gcal_auth_cancel = Some(Arc::clone(&cancel));
                            state.gcal_busy = true;
                            state.gcal_auth_url.clear();
                            state.gcal_msg = if auto_open {
                                tr_s("Opening Google sign-in in browser...", "Membuka login Google di browser...").to_string()
                            } else {
                                tr_s("Generating sign-in link and copying...", "Membuat link login dan menyalin ke clipboard...").to_string()
                            };
                            let st_c = store.clone();
                            let ui_c = ui.clone();
                            rt.spawn(async move {
                                gcal::start_oauth_flow(st_c, ui_c, cid, csec, auto_open, cancel).await;
                            });
                        }
                    }
                } else {
                    let sync_w = measure_action_btn_width(
                        d2d,
                        &["Sync Now", "Syncing"],
                        11.5,
                        5.5,
                    )
                    .max(118.0);
                    if draw_action_btn(
                        d2d,
                        hits,
                        "set_gcal_sync_now",
                        Rect::new(rx, y, sync_w, 26.0),
                        &state.act_gcal_sync,
                        Some(IconId::Refresh),
                        "Sync Now",
                        "Syncing",
                        true,
                        input,
                    ) && state.act_gcal_sync.try_start(input.now_ms, 25_000)
                    {
                        state.gcal_busy = true;
                        state.gcal_msg = tr_s("Syncing Google Calendar...", "Menyinkronkan Google Calendar...").to_string();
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
                        Rect::new(rx + sync_w + 8.0, y + 1.0, 96.0, 24.0),
                        "Disconnect",
                        false,
                        Some(Color::rgb(248, 113, 113)),
                        input,
                    ) && !state.gcal_busy
                    {
                        gcal::disconnect(store, ui);
                        state.gcal_msg = tr_s("Google Calendar disconnected.", "Koneksi Google Calendar diputuskan.").to_string();
                    }
                }
                y += 26.0;

                if !gc_connected && !state.gcal_auth_url.is_empty() {
                    y += 8.0;
                    let link_box = Rect::new(rx, y, rw, 28.0);
                    let copy_w = measure_icon_pill_btn_width(d2d, "Copy", 11.0, 5.0).max(68.0);
                    let cancel_w = 58.0;
                    d2d.fill_rounded_rect(link_box, 8.0, Color::white(0.04));
                    d2d.stroke_rounded_rect(link_box, 8.0, 1.0, Color::white(0.08));
                    d2d.draw_text(
                        &state.gcal_auth_url,
                        Rect::new(link_box.x + 10.0, link_box.y, (link_box.w - copy_w - cancel_w - 22.0).max(60.0), link_box.h),
                        &TextStyle::default()
                            .size(10.0)
                            .mono()
                            .color(TEXT_SECONDARY)
                            .vcenter()
                            .ellipsis(),
                    );
                    if draw_copy_btn(
                        d2d,
                        hits,
                        "set_gcal_copy_url",
                        Rect::new(link_box.right() - cancel_w - copy_w - 8.0, link_box.y + 4.0, copy_w, 20.0),
                        "Copy",
                        input,
                    ) && clipboard::copy_text(&state.gcal_auth_url)
                    {
                        hits.mark_copied("set_gcal_copy_url", input.now_ms);
                        state.gcal_msg = tr_s(
                            "Link copied — paste it in your browser, pick your Google account, and click Allow.",
                            "Link disalin — tempel di browser pilihanmu, pilih akun Google, lalu Allow.",
                        )
                        .to_string();
                    }
                    if draw_pill_btn(
                        d2d,
                        hits,
                        "set_gcal_cancel_url",
                        Rect::new(link_box.right() - cancel_w - 4.0, link_box.y + 4.0, cancel_w, 20.0),
                        "Cancel",
                        false,
                        Some(Color::rgb(248, 113, 113)),
                        input,
                    ) {
                        if let Some(c) = state.gcal_auth_cancel.take() {
                            c.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                        state.gcal_auth_url.clear();
                        state.gcal_busy = false;
                        state.act_gcal_connect.cancel();
                        state.gcal_msg = tr_s("Google sign-in cancelled.", "Login Google dibatalkan.").to_string();
                    }
                    y += 28.0;
                }

                if state.gcal_show_guide {
                    y += 10.0;
                    let guide_r = Rect::new(rx, y, rw, guide_box_h);
                    d2d.fill_rounded_rect(guide_r, 8.0, Color::white(0.035));
                    d2d.stroke_rounded_rect(guide_r, 8.0, 1.0, Color::white(0.07));
                    let num_x = guide_r.x + guide_pad;
                    let text_x = num_x + guide_num_w;
                    let mut sy = guide_r.y + guide_pad;
                    let num_st = TextStyle::default()
                        .size(10.2)
                        .semibold()
                        .color(TEXT_MUTED)
                        .line_height(14.5);
                    for (si, step) in guide_steps.iter().enumerate() {
                        let sh = guide_step_heights[si];
                        d2d.draw_text(
                            &format!("{}.", si + 1),
                            Rect::new(num_x, sy, guide_num_w - 2.0, 15.0),
                            &num_st,
                        );
                        d2d.draw_text(
                            step,
                            Rect::new(text_x, sy, guide_text_w, sh),
                            &guide_step_st,
                        );
                        sy += sh;
                        if si + 1 < guide_steps.len() {
                            sy += guide_step_gap;
                        }
                    }
                    sy += guide_btn_gap;
                    let console_lbl = "Google Console";
                    let console_w = measure_icon_pill_btn_width(d2d, console_lbl, 11.5, 5.5).max(118.0);
                    if draw_icon_pill_btn(
                        d2d,
                        hits,
                        "set_gcal_open_console",
                        Rect::new(text_x, sy, console_w, guide_btn_h),
                        IconId::ExternalLink,
                        11.5,
                        5.5,
                        console_lbl,
                        false,
                        None,
                        input,
                    ) {
                        system::open_url_async("https://console.cloud.google.com/apis/credentials");
                    }
                    y += guide_box_h;
                }

                if !state.gcal_msg.is_empty() {
                    y += 10.0;
                    let msg_a = state
                        .act_gcal_sync
                        .result_alpha(input.now_ms)
                        .min(state.act_gcal_connect.result_alpha(input.now_ms));
                    d2d.draw_text(
                        &state.gcal_msg,
                        Rect::new(rx, y, rw, gc_msg_text_h),
                        &TextStyle::default()
                            .size(10.2)
                            .color(Color::rgb(125, 211, 252).with_alpha(msg_a))
                            .line_height(14.5),
                    );
                }
                draw_highlight_frame(
                    d2d,
                    Rect::new(inner.x, gc_top, w, gc_h),
                    CARD_RADIUS,
                    state,
                    &["google_calendar"],
                    input.now_ms,
                );
                y = gc_top + gc_h + GROUP_GAP;
            }

            // 2. Individual Per-Agent Notch Hooks
            y = group_label(
                d2d,
                inner.x,
                y,
                w,
                tr_s("Coding Agent Hooks", "Hook Agen Coding di Notch"),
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
            let hk_msg_st = TextStyle::default()
                .size(10.2)
                .color(Color::rgb(125, 211, 252))
                .line_height(14.5);
            let hk_msg_h = if state.hooks_msg.is_empty() {
                0.0
            } else {
                let (_, mh) = d2d.measure_text(&state.hooks_msg, rw, &hk_msg_st);
                8.0 + mh.ceil().max(15.0) + 10.0
            };
            let hk_h = (hk_rows.len() as f32 * ROW_H_DETAIL) + hk_msg_h;
            draw_card_box(d2d, Rect::new(inner.x, hk_top, w, hk_h));

            for (i, (target, tid, icon, is_active, is_det)) in hk_rows.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, ROW_H_DETAIL);
                if i > 0 {
                    d2d.draw_line(rx, row_r.y, rx + rw, row_r.y, 1.0, Color::white(0.06));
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
                let b_r = Rect::new(rx, row_r.center_y() - 12.0, 24.0, 24.0);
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
                    TEXT_MUTED
                };
                let sub = if *is_active {
                    if *target == AgentHookTarget::Agy {
                        tr_s(
                            "Active · Questions in Notch (Turbo stays auto).",
                            "Aktif · Pertanyaan di Notch (mode Turbo otomatis).",
                        )
                    } else if *target == AgentHookTarget::Codex
                        && !state.hooks_detail.codex_trusted
                    {
                        tr_s(
                            "Installed · Trust hook in Codex Settings -> Hooks.",
                            "Terpasang · Klik Trust di Codex Settings -> Hooks.",
                        )
                    } else {
                        tr_s(
                            "Active · Permission prompts appear in Notch.",
                            "Aktif · Izin dan pertanyaan muncul di Notch.",
                        )
                    }
                } else if *is_det {
                    tr_s(
                        "Found on this PC — turn on to use in Notch.",
                        "Terdeteksi di PC — aktifkan untuk tampil di Notch.",
                    )
                } else {
                    tr_s(
                        "Off — turn on to install hook for this CLI.",
                        "Nonaktif — aktifkan untuk pasang hook CLI ini.",
                    )
                };
                d2d.draw_text(
                    target.label(),
                    Rect::new(tx, row_r.y + 8.0, tw, 17.0),
                    &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
                );
                d2d.draw_text(
                    sub,
                    Rect::new(tx, row_r.y + 26.0, tw, 16.0),
                    &TextStyle::default()
                        .size(10.5)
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
                        if is_id {
                            format!("Memasang hook {}...", tgt.label())
                        } else {
                            format!("Installing {} hook...", tgt.label())
                        }
                    } else if is_id {
                        format!("Mematikan hook {}...", tgt.label())
                    } else {
                        format!("Removing {} hook...", tgt.label())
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
                y += ROW_H_DETAIL;
            }
            if !state.hooks_msg.is_empty() {
                d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
                d2d.draw_text(
                    &state.hooks_msg,
                    Rect::new(rx, y + 8.0, rw, (hk_msg_h - 18.0).max(15.0)),
                    &hk_msg_st,
                );
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, hk_top, w, hk_h),
                CARD_RADIUS,
                state,
                &["agent_hooks"],
                input.now_ms,
            );
            y = hk_top + hk_h + GROUP_GAP;
        }

        SettingsSection::Layout => {
            y = group_label(d2d, inner.x, y, w, tr_s("Visible Tabs", "Tab yang Ditampilkan"));
            let tabs_top = y;
            let tabs = [
                ("desk", "Focus"),
                ("files", tr_s("Files", "Berkas")),
                ("music", tr_s("Music", "Musik")),
                ("cal", tr_s("Calendar", "Kalender")),
                ("conversation", "Chat AI"),
                ("teleprompter", "Teleprompter"),
            ];
            let tabs_h = tabs.len() as f32 * ROW_H_SINGLE;
            draw_card_box(d2d, Rect::new(inner.x, tabs_top, w, tabs_h));
            for (i, (k, lbl)) in tabs.iter().enumerate() {
                let row_r = Rect::new(inner.x, y, w, ROW_H_SINGLE);
                if i > 0 {
                    d2d.draw_line(
                        row_r.x + CARD_PAD_X,
                        row_r.y,
                        row_r.right() - CARD_PAD_X,
                        row_r.y,
                        1.0,
                        Color::white(0.06),
                    );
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
                y += ROW_H_SINGLE;
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, tabs_top, w, tabs_h),
                CARD_RADIUS,
                state,
                &["layout_tabs", "teleprompter"],
                input.now_ms,
            );
            y = tabs_top + tabs_h + GROUP_GAP;
        }

        SettingsSection::General => {
            let rx = inner.x + CARD_PAD_X;
            let rw = w - CARD_PAD_X * 2.0;

            // 1. Language (top of General, moved from Notch)
            y = group_label(d2d, inner.x, y, w, tr_s("Language", "Bahasa"));
            let lang_top = y;
            let lang_h = 44.0;
            draw_card_box(d2d, Rect::new(inner.x, lang_top, w, lang_h));
            let lang_seg_w = 172.0;
            d2d.draw_text(
                tr_s("App Language", "Bahasa Aplikasi"),
                Rect::new(rx, y, (rw - lang_seg_w - 8.0).max(90.0), lang_h),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            if let Some(lang) = draw_segmented(
                d2d,
                hits,
                "set_ui_lang",
                Rect::new(rx + rw - lang_seg_w, y + 9.0, lang_seg_w, 26.0),
                &[("en", "English"), ("id", "Indonesia")],
                &settings.ui_language,
                None,
                input,
            ) {
                patch_str(store, ui, "uiLanguage", &lang);
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, lang_top, w, lang_h),
                CARD_RADIUS,
                state,
                &["ui_language"],
                input.now_ms,
            );
            y = lang_top + lang_h + GROUP_GAP;

            // 2. Appearance
            y = group_label(d2d, inner.x, y, w, tr_s("Appearance", "Tampilan"));
            let app_top = y;
            let app_h = ROW_H_SINGLE + ROW_H_DETAIL * 2.0;
            draw_card_box(d2d, Rect::new(inner.x, app_top, w, app_h));
            let st_seg_w = 148.0;
            d2d.draw_text(
                "Style",
                Rect::new(rx, y, (rw - st_seg_w - 8.0).max(90.0), ROW_H_SINGLE),
                &TextStyle::default().size(12.0).medium().color(TEXT_PRIMARY).vcenter().ellipsis(),
            );
            if let Some(st_id) = draw_segmented(
                d2d,
                hits,
                "set_style",
                Rect::new(rx + rw - st_seg_w, y + 7.0, st_seg_w, 26.0),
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
            y += ROW_H_SINGLE;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_music_glow",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                "Music Glow",
                Some(tr_s(
                    "Adds a soft glow behind the notch while music plays.",
                    "Menampilkan cahaya lembut di belakang notch saat musik diputar.",
                )),
                settings.ambient_video,
                false,
                input,
            ) {
                patch_bool(store, ui, "ambientVideo", v);
            }
            y += ROW_H_DETAIL;
            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_alb_tint",
                Rect::new(inner.x, y, w, ROW_H_DETAIL),
                tr_s("Album Colors", "Warna Sampul Album"),
                Some(tr_s(
                    "Matches notch accent color to the active album cover.",
                    "Menyesuaikan warna aksen notch dengan sampul album aktif.",
                )),
                settings.album_tint,
                false,
                input,
            ) {
                patch_bool(store, ui, "albumTint", v);
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, app_top, w, app_h),
                CARD_RADIUS,
                state,
                &["appearance_style"],
                input.now_ms,
            );
            y = app_top + app_h + GROUP_GAP;

            // 3. App Updates (dynamic wrapped height so status text never clips at narrow widths)
            y = group_label(d2d, inner.x, y, w, tr_s("App Updates", "Pembaruan Aplikasi"));
            let upd_top = y;
            let upd_info = state.update_info.clone();
            let headline = match &upd_info {
                Some(info) => {
                    if is_id {
                        format!(
                            "Pembaruan tersedia: v{} (terpasang v{})",
                            info.version,
                            updater::CURRENT_VERSION
                        )
                    } else {
                        format!(
                            "Update available: v{} (installed v{})",
                            info.version,
                            updater::CURRENT_VERSION
                        )
                    }
                }
                None => {
                    if is_id {
                        format!("Versi terpasang: SelaBar v{}", updater::CURRENT_VERSION)
                    } else {
                        format!("Installed version: SelaBar v{}", updater::CURRENT_VERSION)
                    }
                }
            };
            let subline = if state.act_update_check.is_running() {
                tr_s("Checking latest release on GitHub...", "Memeriksa rilis terbaru di GitHub...")
            } else if !state.update_status.is_empty() {
                state.update_status.as_str()
            } else {
                tr_s(
                    "Connected to github.com/kyyyyraa/SelaBar",
                    "Terhubung ke github.com/kyyyyraa/SelaBar",
                )
            };
            let chk_w = measure_action_btn_width(d2d, &["Check Update", "Checking"], 11.5, 5.5).max(114.0);
            let text_w = (rw - chk_w - 10.0).max(120.0);
            let upd_sub_st = TextStyle::default().size(10.5).color(TEXT_MUTED).line_height(14.5);
            let (_, upd_sub_h) = d2d.measure_text(subline, text_w, &upd_sub_st);
            let upd_sub_h = upd_sub_h.ceil().max(16.0);
            let upd_hdr_h = (10.0 + 18.0 + 4.0 + upd_sub_h + 10.0).max(54.0);
            let upd_avail_h = if upd_info.is_some() { 38.0 } else { 0.0 };
            let upd_h = upd_hdr_h + upd_avail_h + 42.0;
            draw_card_box(d2d, Rect::new(inner.x, upd_top, w, upd_h));
            let head_r = Rect::new(rx, y + 10.0, text_w, 18.0);
            let head_h = hits.register(
                "set_upd_repo_head",
                head_r,
                CursorKind::Pointer,
                Some(
                    tr_s(
                        "Open SelaBar GitHub repository (github.com/kyyyyraa/SelaBar)",
                        "Buka repositori GitHub SelaBar (github.com/kyyyyraa/SelaBar)",
                    )
                    .to_string(),
                ),
                input,
            );
            d2d.draw_text(
                &headline,
                head_r,
                &TextStyle::default()
                    .size(12.0)
                    .semibold()
                    .color(if upd_info.is_some() {
                        Color::rgb(110, 231, 183)
                    } else if head_h.hovered {
                        Color::rgb(147, 197, 253)
                    } else {
                        TEXT_PRIMARY
                    })
                    .vcenter()
                    .ellipsis(),
            );
            if head_h.clicked {
                system::open_url_async(updater::REPO_URL);
            }
            let upd_sub_a = state.act_update_check.result_alpha(input.now_ms);
            d2d.draw_text(
                subline,
                Rect::new(rx, y + 32.0, text_w, upd_sub_h),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED.with_alpha(TEXT_MUTED.a * upd_sub_a))
                    .line_height(14.5),
            );
            if draw_action_btn(
                d2d,
                hits,
                "set_upd_check",
                Rect::new(rx + rw - chk_w, y + 12.0, chk_w, 24.0),
                &state.act_update_check,
                Some(IconId::Refresh),
                "Check Update",
                "Checking",
                false,
                input,
            ) && !state.update_downloading
                && state.act_update_check.try_start(input.now_ms, 20_000)
            {
                state.update_checking = true;
                state.update_status = tr_s(
                    "Checking latest release on GitHub...",
                    "Memeriksa rilis terbaru di GitHub...",
                )
                .to_string();
                let u = ui.clone();
                rt.spawn(async move {
                    let outcome = updater::check_latest_release().await;
                    u.send(UiEvent::UpdateCheckDone {
                        manual: true,
                        outcome,
                    });
                });
            }
            y += upd_hdr_h;

            if let Some(info) = upd_info {
                let dl_lbl = if state.update_downloading {
                    tr_s("Downloading...", "Mengunduh...")
                } else {
                    "Download & Install"
                };
                if draw_primary_btn(
                    d2d,
                    hits,
                    "set_upd_install",
                    Rect::new(rx, y + 2.0, 142.0, 26.0),
                    dl_lbl,
                    input,
                ) && !state.update_downloading
                {
                    state.update_downloading = true;
                    state.update_status = if is_id {
                        format!("Mengunduh SelaBar v{} dari GitHub...", info.version)
                    } else {
                        format!("Downloading SelaBar v{} from GitHub...", info.version)
                    };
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
                    Rect::new(rx + 150.0, y + 3.0, 108.0, 24.0),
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
                y += upd_avail_h;
            }

            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            let tut_label = "Tutorial";
            let star_label = "Star";
            let repo_label = "Repository";
            let pill_style = TextStyle::default().size(11.0).medium().nowrap();
            let (tut_tw, _) = d2d.measure_text(tut_label, 200.0, &pill_style);
            let tut_w = (tut_tw.ceil() + 24.0).max(68.0);
            let upd_icon_size = 12.0;
            let upd_icon_gap = 5.5;
            let star_w =
                measure_icon_pill_btn_width(d2d, star_label, upd_icon_size, upd_icon_gap);
            let repo_w =
                measure_icon_pill_btn_width(d2d, repo_label, upd_icon_size, upd_icon_gap);
            let btn_gap = 8.0;
            if draw_pill_btn(
                d2d,
                hits,
                "set_upd_tutorial_btn",
                Rect::new(rx, y + 9.0, tut_w, 24.0),
                tut_label,
                false,
                None,
                input,
            ) {
                state.open_tutorial_requested = true;
            }
            if draw_icon_pill_btn(
                d2d,
                hits,
                "set_upd_star_btn",
                Rect::new(rx + tut_w + btn_gap, y + 9.0, star_w, 24.0),
                IconId::Star,
                upd_icon_size,
                upd_icon_gap,
                star_label,
                false,
                None,
                input,
            ) {
                system::open_url_async(updater::REPO_URL);
            }
            if draw_icon_pill_btn(
                d2d,
                hits,
                "set_upd_repo_btn",
                Rect::new(rx + tut_w + star_w + btn_gap * 2.0, y + 9.0, repo_w, 24.0),
                IconId::LogoGitHub,
                upd_icon_size,
                upd_icon_gap,
                repo_label,
                false,
                None,
                input,
            ) {
                system::open_url_async(updater::REPO_URL);
            }
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, upd_top, w, upd_h),
                CARD_RADIUS,
                state,
                &["update"],
                input.now_ms,
            );
            y = upd_top + upd_h + GROUP_GAP;

            // 4. System
            y = group_label(d2d, inner.x, y, w, tr_s("System", "Sistem"));
            if state.displays.is_empty() {
                state.displays = display::get_displays_info();
            }
            let sys_top = y;
            let disp_row_h = 70.0;
            let sys_h = ROW_H_SINGLE + ROW_H_DETAIL * 4.0 + disp_row_h;
            draw_card_box(d2d, Rect::new(inner.x, sys_top, w, sys_h));

            let row0 = Rect::new(inner.x, y, w, ROW_H_SINGLE);
            if let Some(v) = grouped_toggle_row(
                d2d,
                hits,
                "set_boot",
                row0,
                tr_s("Start with Windows", "Jalankan saat Windows dimulai"),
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
            y += ROW_H_SINGLE;

            let sys_detail_rows = [
                (
                    "set_hide_fs",
                    "hideOnFullscreen",
                    tr_s("Hide in Fullscreen", "Sembunyikan saat Layar Penuh"),
                    tr_s(
                        "Hides the notch during fullscreen videos, games, and F11.",
                        "Sembunyikan notch saat video layar penuh, gim, atau F11.",
                    ),
                    settings.hide_on_fullscreen,
                    false,
                ),
                (
                    "set_hide_cap",
                    "hideInScreenshots",
                    tr_s("Hide in Screenshots", "Sembunyikan di Tangkapan Layar"),
                    if settings.notch_style == "glass" {
                        tr_s(
                            "Always enabled while Glass style is active.",
                            "Selalu aktif saat gaya Glass dipilih.",
                        )
                    } else {
                        tr_s(
                            "Also hides the notch during screen recording and sharing.",
                            "Juga menyembunyikan notch saat rekam atau berbagi layar.",
                        )
                    },
                    settings.notch_style == "glass" || settings.hide_in_screenshots,
                    settings.notch_style == "glass",
                ),
                (
                    "set_tuck_br",
                    "tuckForBrowsers",
                    tr_s("Shrink Over Browsers", "Kecilkan di Atas Browser"),
                    tr_s(
                        "Keeps browser tabs visible and easy to click.",
                        "Menjaga tab browser tetap terlihat dan mudah diklik.",
                    ),
                    settings.tuck_for_browsers,
                    false,
                ),
                (
                    "set_clip_secrets",
                    "clipboardKeepSecrets",
                    tr_s("Keep Copied Passwords", "Simpan Kata Sandi yang Disalin"),
                    tr_s(
                        "Stores copied passwords hidden and encrypted in history.",
                        "Disamarkan dan dienkripsi di riwayat clipboard.",
                    ),
                    settings.clipboard_keep_secrets,
                    false,
                ),
            ];
            for (hit_id, key, lbl, detail, cur, dis) in sys_detail_rows {
                let rr = Rect::new(inner.x, y, w, ROW_H_DETAIL);
                d2d.draw_line(rx, rr.y, rx + rw, rr.y, 1.0, Color::white(0.06));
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
                y += ROW_H_DETAIL;
            }

            d2d.draw_line(rx, y, rx + rw, y, 1.0, Color::white(0.06));
            d2d.draw_text(
                "Display",
                Rect::new(rx, y + 7.0, 148.0, 22.0),
                &TextStyle::default()
                    .size(12.0)
                    .medium()
                    .color(TEXT_PRIMARY)
                    .vcenter()
                    .ellipsis(),
            );
            let disp_summary = if state.act_disp_rescan.is_running() {
                tr_s("Scanning displays...", "Memindai layar...").to_string()
            } else if state.displays.len() <= 1 {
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
            let disp_a = state.act_disp_rescan.result_alpha(input.now_ms);
            d2d.draw_text(
                &disp_summary,
                Rect::new(rx + 150.0, y + 7.0, (rw - 178.0).max(60.0), 22.0),
                &TextStyle::default()
                    .size(10.5)
                    .color(TEXT_MUTED.with_alpha(TEXT_MUTED.a * disp_a))
                    .right()
                    .vcenter()
                    .ellipsis(),
            );
            let disp_ref_r = Rect::new(rx + rw - 20.0, y + 8.0, 20.0, 20.0);
            if draw_action_icon_btn(
                d2d,
                hits,
                "set_disp_refresh",
                disp_ref_r,
                &state.act_disp_rescan,
                IconId::Refresh,
                11.5,
                Color::white(0.68),
                Color::white(0.09),
                Some(tr_s("Rescan connected displays", "Deteksi ulang layar terhubung")),
                input,
            ) && state.act_disp_rescan.try_start(input.now_ms, 8_000)
            {
                let u_c = ui.clone();
                rt.spawn_blocking(move || {
                    let list = display::get_displays_info();
                    u_c.send(UiEvent::DisplaysChanged(list));
                });
            }

            let pill_y = y + 36.0;
            let mut dx = rx;
            let max_dx = rx + rw;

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
                    Color::white(0.92)
                } else {
                    TEXT_SECONDARY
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
            let prim_w = 70.0;
            if draw_disp_pill(
                d2d,
                hits,
                "set_disp_primary",
                Rect::new(dx, pill_y, prim_w, 23.0),
                tr_s("Primary", "Utama"),
                is_primary_sel,
                tr_s("Always pin SelaBar to Primary display", "Selalu tampil di layar utama").to_string(),
            ) {
                patch_str(store, ui, "selectedDisplayId", "primary");
                display::sync_notch_window(ui.get_hwnd(), store);
            }
            dx += prim_w + 6.0;

            let is_cursor_sel = matches!(
                settings.selected_display_id.as_str(),
                "cursor" | "follow" | "all"
            );
            let cur_lbl = tr_s("Follow Cursor", "Ikuti Kursor");
            let cur_w = 98.0;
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
                let mw = 70.0;
                if dx + mw > max_dx {
                    break;
                }
                let lbl = if mon.is_primary {
                    format!("Display {}*", i + 1)
                } else {
                    format!("Display {}", i + 1)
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
            draw_highlight_frame(
                d2d,
                Rect::new(inner.x, sys_top, w, sys_h),
                CARD_RADIUS,
                state,
                &["start_on_boot", "hide_visibility", "display"],
                input.now_ms,
            );
            y = sys_top + sys_h + GROUP_GAP;

            // 5. Data Backup (dynamic wrapped description and status message heights)
            if state.backups.is_none() {
                state.backups = Some(store.list_backups());
            }
            let backups = state.backups.clone().unwrap_or_default();
            y = group_label(d2d, inner.x, y, w, tr_s("Data Backup", "Cadangan Data"));
            let bk_desc = if backups.is_empty() {
                tr_s(
                    "The first backup is created automatically on your next change.",
                    "Cadangan pertama dibuat otomatis saat ada perubahan berikutnya.",
                )
            } else {
                tr_s(
                    "Restores settings, chats, tasks, and calendar to the selected day.",
                    "Mengembalikan setelan, obrolan, tugas, dan kalender ke hari itu.",
                )
            };
            let bk_desc_st = TextStyle::default().size(10.8).color(TEXT_SECONDARY).line_height(15.0);
            let (_, bk_desc_h) = d2d.measure_text(bk_desc, rw, &bk_desc_st);
            let bk_desc_h = bk_desc_h.ceil().max(16.0);
            let bk_msg_st = TextStyle::default()
                .size(10.2)
                .color(Color::rgb(125, 211, 252))
                .line_height(14.5);
            let bk_msg_h = if state.backup_msg.is_empty() {
                0.0
            } else {
                let (_, mh) = d2d.measure_text(&state.backup_msg, rw, &bk_msg_st);
                8.0 + mh.ceil().max(15.0)
            };
            let bk_pills_h = if backups.is_empty() { 0.0 } else { 8.0 + 24.0 };
            let bk_card = Rect::new(inner.x, y, w, 12.0 + bk_desc_h + bk_pills_h + bk_msg_h + 12.0);
            draw_card_box(d2d, bk_card);
            d2d.draw_text(
                bk_desc,
                Rect::new(rx, bk_card.y + 12.0, rw, bk_desc_h),
                &bk_desc_st,
            );
            let mut bk_cur_y = bk_card.y + 12.0 + bk_desc_h;
            if !backups.is_empty() {
                bk_cur_y += 8.0;
                let mut bx = rx;
                for (i, b) in backups.iter().enumerate() {
                    let armed = state.backup_armed.as_ref() == Some(&b.path);
                    let label = if armed {
                        tr_s("Click again to restore", "Klik lagi untuk pulihkan").to_string()
                    } else {
                        b.label.clone()
                    };
                    let bw = 22.0 + label.chars().count() as f32 * 6.0;
                    if bx + bw > bk_card.right() - CARD_PAD_X {
                        break;
                    }
                    let tint = armed.then(|| Color::rgb(251, 191, 36));
                    if draw_pill_btn(
                        d2d,
                        hits,
                        &format!("set_backup_{i}"),
                        Rect::new(bx, bk_cur_y, bw, 24.0),
                        &label,
                        armed,
                        tint,
                        input,
                    ) {
                        if armed {
                            state.backup_armed = None;
                            state.backup_msg = match store.restore_backup(Some(ui), &b.path) {
                                Ok(()) => tr_s("Data restored.", "Data sudah dipulihkan.").to_string(),
                                Err(e) => e,
                            };
                            state.backups = None;
                        } else {
                            state.backup_armed = Some(b.path.clone());
                            state.backup_msg.clear();
                        }
                    }
                    bx += bw + 6.0;
                }
                bk_cur_y += 24.0;
            }
            if !state.backup_msg.is_empty() {
                d2d.draw_text(
                    &state.backup_msg,
                    Rect::new(rx, bk_cur_y + 8.0, rw, (bk_msg_h - 8.0).max(15.0)),
                    &bk_msg_st,
                );
            }
            y += bk_card.h + GROUP_GAP;

            let q_card = Rect::new(inner.x, y, w, 46.0);
            draw_card_box(d2d, q_card);
            let quit_w = if is_id { 114.0 } else { 96.0 };
            d2d.draw_text(
                tr_s("Stop and exit SelaBar", "Hentikan dan tutup SelaBar"),
                Rect::new(rx, q_card.y, (rw - quit_w - 10.0).max(90.0), q_card.h),
                &TextStyle::default().size(11.5).color(TEXT_SECONDARY).vcenter().ellipsis(),
            );
            if draw_pill_btn(
                d2d,
                hits,
                "set_quit_app",
                Rect::new(rx + rw - quit_w, q_card.center_y() - 12.0, quit_w, 24.0),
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
            y += q_card.h + GROUP_GAP;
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
        Rect::new(x + 2.0, y, w - 4.0, GROUP_LABEL_H),
        &TextStyle::default()
            .size(11.0)
            .medium()
            .color(TEXT_GROUP)
            .vcenter()
            .ellipsis(),
    );
    y + GROUP_LABEL_H + GROUP_LABEL_GAP
}

fn localize_voice_label(raw: &str, is_id: bool) -> String {
    if !is_id {
        return raw.to_string();
    }
    raw.replace("(Online • Fallback Offline)", "(Online · cadangan offline)")
        .replace("• Local Neural", "· Lokal")
        .replace("→ Offline Fallback", "· cadangan offline")
        .replace("Windows System SAPI5 (Offline)", "Suara bawaan Windows (Offline)")
}

fn draw_card_box(d2d: &mut D2dEngine, rect: Rect) {
    d2d.fill_rounded_rect(rect, CARD_RADIUS, Color::white(0.036));
    d2d.stroke_rounded_rect(rect, CARD_RADIUS, 1.0, Color::white(0.07));
}

/// High-contrast monochrome primary CTA pill (calm off-white surface, obsidian text — zero neon glare),
/// with smooth hover brightness and subtle `0.97` press scale.
fn draw_primary_btn(
    d2d: &mut D2dEngine,
    hits: &mut HitRegistry,
    id: &str,
    rect: Rect,
    label: &str,
    input: &UiInput,
) -> bool {
    let h = hits.register(id, rect, CursorKind::Pointer, None, input);
    let (hov, prs) = hits.step_btn_motion(id, h.hovered, h.down, input.dt);
    let draw_r = scale_rect_center(rect, 1.0 - 0.03 * prs);
    let r = (draw_r.h * 0.5).min(12.0);
    d2d.fill_rounded_rect(
        draw_r,
        r,
        Color::white(0.88 + 0.10 * hov),
    );
    d2d.draw_text(
        label,
        draw_r.inset(8.0, 0.0),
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

    let tx = row_r.x + CARD_PAD_X;
    let tw = (row_r.w - 60.0).max(80.0);
    if let Some(sub) = detail {
        d2d.draw_text(
            label,
            Rect::new(tx, row_r.y + 8.0, tw, 17.0),
            &TextStyle::default()
                .size(12.0)
                .medium()
                .color(if disabled { TEXT_DISABLED } else { TEXT_PRIMARY })
                .vcenter()
                .ellipsis(),
        );
        d2d.draw_text(
            sub,
            Rect::new(tx, row_r.y + 26.0, tw, 16.0),
            &TextStyle::default()
                .size(10.5)
                .color(TEXT_MUTED)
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
                .color(if disabled { TEXT_DISABLED } else { TEXT_PRIMARY })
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

    #[test]
    fn search_lands_moved_settings_in_updated_sections() {
        let lang = search_settings_index("bahasa");
        assert_eq!(lang[0].key, "ui_language");
        assert_eq!(lang[0].section, SettingsSection::General);

        let local_tts = search_settings_index("local neural tts");
        assert!(local_tts.iter().any(|i| i.key == "local_tts" && i.section == SettingsSection::Voice));

        let scan_tts = search_settings_index("scan tts");
        assert!(scan_tts.iter().any(|i| i.key == "local_tts" && i.section == SettingsSection::Voice));

        let weather = search_settings_index("cuaca");
        assert_eq!(weather[0].key, "weather");
        assert_eq!(weather[0].section, SettingsSection::Companion);

        let display = search_settings_index("monitor");
        assert_eq!(display[0].key, "display");
        assert_eq!(display[0].section, SettingsSection::General);

        let tele = search_settings_index("teleprompter");
        assert_eq!(tele[0].key, "layout_tabs");
        assert_eq!(tele[0].section, SettingsSection::Layout);
    }

    #[test]
    fn search_preserves_legacy_technical_keywords() {
        assert!(search_settings_index("ring-buffer").iter().any(|i| i.key == "ai_screen_stream"));
        assert!(search_settings_index("fast decider").iter().any(|i| i.key == "ai_fast_decider"));
        assert!(search_settings_index("masking window lain").iter().any(|i| i.key == "ai_private_window"));
        assert!(search_settings_index("realtime duplex").iter().any(|i| i.key == "live_voice_engine"));
        assert!(search_settings_index("deskdive").iter().any(|i| i.key == "dive_mode"));
        assert!(search_settings_index("dxgi").iter().any(|i| i.key == "dexter_gpu"));
        assert!(search_settings_index("streaming aksi per-baris").iter().any(|i| i.key == "ai_streaming_actions"));
    }

    #[test]
    fn search_finds_part_b_english_and_indonesian_terms() {
        // Common English terms restored in ID mode + their Indonesian equivalents both resolve
        let cases: &[(&str, &str)] = &[
            ("refresh", "ai_usage"),
            ("muat ulang", "ai_usage"),
            ("scan", "local_tts"),
            ("pindai", "local_tts"),
            ("now playing", "home_cards"),
            ("sedang diputar", "home_cards"),
            ("focus", "focus_minutes"),
            ("fokus", "focus_minutes"),
            ("local router", "ai_router"),
            ("router lokal", "ai_router"),
            ("remote server", "dexter_remote"),
            ("server jarak jauh", "dexter_remote"),
            ("test mic", "mic_test"),
            ("tes mikrofon", "mic_test"),
            ("test voice", "local_tts"),
            ("global shortcuts", "hotkeys"),
            ("pintasan global", "hotkeys"),
            ("dictate to cursor", "hotkeys"),
            ("dikte", "hotkeys"),
            ("setup guide", "google_calendar"),
            ("sync now", "google_calendar"),
            ("music glow", "appearance_style"),
            ("cahaya musik", "appearance_style"),
            ("style", "appearance_style"),
            ("gaya", "appearance_style"),
            ("check update", "update"),
            ("cek pembaruan", "update"),
            ("release notes", "update"),
            ("tutorial", "update"),
            ("display", "display"),
            ("layar", "display"),
            ("hook", "agent_hooks"),
        ];
        for (query, expected_key) in cases {
            let hits = search_settings_index(query);
            assert!(
                hits.iter().any(|i| i.key == *expected_key),
                "query '{}' did not find expected setting '{}'",
                query,
                expected_key
            );
        }
    }
}

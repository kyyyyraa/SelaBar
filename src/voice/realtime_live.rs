//! Native full-duplex WebSocket Live Voice client for Gemini Live API and OpenAI Realtime API.

use crate::backend::store::StoreManager;
use crate::backend::BackendServices;
use crate::events::UiEvent;
use crate::voice::mic::MicCapture;
use crate::voice::vad::{BargeInMonitor, VoiceActivityDetector};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream};
use crossbeam_channel::{bounded, Sender};
use http::header::{HeaderName, HeaderValue};
use native_tls::{TlsConnector, TlsStream};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::ErrorKind;
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

pub const DEFAULT_GEMINI_LIVE_MODEL: &str = "gemini-2.5-flash-native-audio-preview-12-2025";
pub const DEFAULT_GEMINI_VOICE_NAME: &str = "Aoede";
pub const DEFAULT_OPENAI_REALTIME_MODEL: &str = "gpt-4o-realtime-preview";
pub const DEFAULT_OPENAI_VOICE_NAME: &str = "alloy";

const PLAYBACK_SRC_RATE: u32 = 24_000;
const MAX_PLAYBACK_SAMPLES: usize = PLAYBACK_SRC_RATE as usize * 15; // 15s cap
const MAX_TRANSCRIPT_CHARS: usize = 600;
const BARGE_IN_TAIL_MS: u64 = 450;
const PLAYBACK_ONSET_IGNORE_MS: u64 = 400;
const SCREEN_FRAME_MIN_INTERVAL_MS: u64 = 2_500;
const WS_KEEPALIVE_PING_SECS: u64 = 15;
const MAX_TRANSIENT_RECONNECTS: u32 = 3;
const RECONNECT_TOOL_SUMMARY_WINDOW_SECS: u64 = 12;

pub const AUTO_CLOSE_TOOL_NAME: &str = "end_conversation";
pub const AUTO_CLOSE_POST_AUDIO_TAIL_MS: u64 = 250;
pub const AUTO_CLOSE_DIVE_HOLD_MS: u64 = 1_600;
pub const AUTO_CLOSE_SILENT_AFTER_TURN_MS: u64 = 350;
pub const AUTO_CLOSE_ALREADY_SPOKEN_QUIET_MS: u64 = 1_200;
pub const AUTO_CLOSE_SILENT_HARD_TIMEOUT_MS: u64 = 5_000;
pub const AUTO_CLOSE_PLAYING_HARD_CEILING_MS: u64 = 20_000;

pub fn is_end_conversation_tool(name: &str) -> bool {
    name.trim().eq_ignore_ascii_case(AUTO_CLOSE_TOOL_NAME)
}

/// Snapshot of runtime signals fed into the pure `AutoCloseState::evaluate` decision function.
#[derive(Debug, Clone, Copy, Default)]
pub struct AutoCloseCheck {
    pub now_ms: u64,
    pub active_desktop_tasks: usize,
    pub is_playing_audio: bool,
    pub playback_queue_len: usize,
    pub last_audio_ms: u64,
    pub dive_mode: bool,
    pub has_farewell_text: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoCloseAction {
    KeepOpen,
    Pending,
    CloseNow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndCallDecision {
    DeclinedWithAction,
    DeferredForActiveTask,
    AlreadySpokeFarewell,
    RequestSingleFarewell,
}

/// Pure state machine governing when a realtime live voice session should close after a goodbye.
#[derive(Debug, Clone, Default)]
pub struct AutoCloseState {
    pending: bool,
    armed_at_ms: u64,
    last_activity_ms: u64,
    waiting_for_tasks: bool,
    model_turn_complete: bool,
    turn_completed_at_ms: u64,
    saw_farewell_audio: bool,
    saw_farewell_text: bool,
    suppress_duplicate_speech: bool,
    already_spoke_before_tool: bool,
}

impl AutoCloseState {
    pub fn is_pending(&self) -> bool {
        self.pending
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn on_end_conversation_call(
        &mut self,
        now_ms: u64,
        active_desktop_tasks: usize,
        has_action_in_same_batch: bool,
        already_spoke_farewell: bool,
        had_audio_before_tool: bool,
    ) -> EndCallDecision {
        if has_action_in_same_batch {
            self.reset();
            return EndCallDecision::DeclinedWithAction;
        }
        if active_desktop_tasks > 0 {
            self.pending = true;
            self.armed_at_ms = now_ms;
            self.last_activity_ms = now_ms;
            self.waiting_for_tasks = true;
            self.model_turn_complete = false;
            self.turn_completed_at_ms = 0;
            self.saw_farewell_audio = false;
            self.saw_farewell_text = false;
            self.suppress_duplicate_speech = false;
            self.already_spoke_before_tool = false;
            return EndCallDecision::DeferredForActiveTask;
        }
        if already_spoke_farewell {
            self.pending = true;
            self.armed_at_ms = now_ms;
            self.last_activity_ms = now_ms;
            self.waiting_for_tasks = false;
            self.model_turn_complete = false;
            self.turn_completed_at_ms = 0;
            self.saw_farewell_audio = had_audio_before_tool;
            self.saw_farewell_text = true;
            self.suppress_duplicate_speech = true;
            self.already_spoke_before_tool = true;
            return EndCallDecision::AlreadySpokeFarewell;
        }
        self.pending = true;
        self.armed_at_ms = now_ms;
        self.last_activity_ms = now_ms;
        self.waiting_for_tasks = false;
        self.model_turn_complete = false;
        self.turn_completed_at_ms = 0;
        self.saw_farewell_audio = false;
        self.saw_farewell_text = false;
        self.suppress_duplicate_speech = false;
        self.already_spoke_before_tool = false;
        EndCallDecision::RequestSingleFarewell
    }

    pub fn on_desktop_task_started(&mut self) {
        if self.pending && !self.waiting_for_tasks {
            self.reset();
        }
    }

    pub fn on_all_tasks_delivered(&mut self, now_ms: u64) {
        if self.pending && self.waiting_for_tasks {
            self.waiting_for_tasks = false;
            self.armed_at_ms = now_ms;
            self.last_activity_ms = now_ms;
            self.model_turn_complete = false;
            self.turn_completed_at_ms = 0;
            self.saw_farewell_audio = false;
            self.saw_farewell_text = false;
        }
    }

    pub fn on_user_spoke(&mut self) -> bool {
        if self.pending {
            self.reset();
            return true;
        }
        false
    }

    /// Returns `false` if duplicate post-tool farewell audio should be dropped.
    pub fn on_model_audio(&mut self, now_ms: u64) -> bool {
        if self.pending && self.suppress_duplicate_speech {
            return false;
        }
        if self.pending {
            self.saw_farewell_audio = true;
            self.last_activity_ms = now_ms;
            self.model_turn_complete = false;
        }
        true
    }

    /// Returns `false` if duplicate post-tool farewell transcript should be dropped.
    pub fn on_model_transcript(&mut self, now_ms: u64) -> bool {
        if self.pending && self.suppress_duplicate_speech {
            return false;
        }
        if self.pending {
            self.saw_farewell_text = true;
            self.last_activity_ms = now_ms;
            self.model_turn_complete = false;
        }
        true
    }

    pub fn on_turn_complete(&mut self, now_ms: u64) {
        // Ignore an empty turn completion (such as OpenAI response.done right after a function call
        // before response.create speaks) so we wait for the actual farewell or the silent timeout.
        if self.pending
            && !self.waiting_for_tasks
            && (self.already_spoke_before_tool || self.saw_farewell_audio || self.saw_farewell_text)
        {
            self.model_turn_complete = true;
            self.turn_completed_at_ms = now_ms;
            self.last_activity_ms = now_ms;
        }
    }

    pub fn evaluate(&self, c: AutoCloseCheck) -> AutoCloseAction {
        if !self.pending {
            return AutoCloseAction::KeepOpen;
        }
        if self.waiting_for_tasks || c.active_desktop_tasks > 0 {
            return AutoCloseAction::Pending;
        }

        let audio_busy = !c.dive_mode && (c.is_playing_audio || c.playback_queue_len > 0);
        if audio_busy {
            return if c.now_ms.saturating_sub(self.armed_at_ms) >= AUTO_CLOSE_PLAYING_HARD_CEILING_MS
            {
                AutoCloseAction::CloseNow
            } else {
                AutoCloseAction::Pending
            };
        }

        if self.model_turn_complete {
            if c.dive_mode {
                if self.already_spoke_before_tool || self.saw_farewell_text || c.has_farewell_text {
                    let hold = if c.has_farewell_text || self.saw_farewell_text {
                        AUTO_CLOSE_DIVE_HOLD_MS
                    } else {
                        AUTO_CLOSE_SILENT_AFTER_TURN_MS
                    };
                    return if c.now_ms.saturating_sub(self.turn_completed_at_ms) >= hold {
                        AutoCloseAction::CloseNow
                    } else {
                        AutoCloseAction::Pending
                    };
                }
            } else if self.saw_farewell_audio {
                let since_audio = if c.last_audio_ms > 0 {
                    c.now_ms.saturating_sub(c.last_audio_ms)
                } else {
                    c.now_ms.saturating_sub(self.turn_completed_at_ms)
                };
                return if since_audio >= AUTO_CLOSE_POST_AUDIO_TAIL_MS {
                    AutoCloseAction::CloseNow
                } else {
                    AutoCloseAction::Pending
                };
            }
        }

        if self.already_spoke_before_tool {
            if c.dive_mode {
                let hold = if c.has_farewell_text {
                    AUTO_CLOSE_DIVE_HOLD_MS
                } else {
                    AUTO_CLOSE_ALREADY_SPOKEN_QUIET_MS
                };
                return if c.now_ms.saturating_sub(self.armed_at_ms) >= hold {
                    AutoCloseAction::CloseNow
                } else {
                    AutoCloseAction::Pending
                };
            }
            let since_audio = if c.last_audio_ms > 0 {
                c.now_ms.saturating_sub(c.last_audio_ms)
            } else {
                c.now_ms.saturating_sub(self.armed_at_ms)
            };
            return if since_audio >= AUTO_CLOSE_POST_AUDIO_TAIL_MS
                && c.now_ms.saturating_sub(self.armed_at_ms) >= AUTO_CLOSE_ALREADY_SPOKEN_QUIET_MS
            {
                AutoCloseAction::CloseNow
            } else {
                AutoCloseAction::Pending
            };
        }

        if c.now_ms.saturating_sub(self.last_activity_ms) >= AUTO_CLOSE_SILENT_HARD_TIMEOUT_MS {
            AutoCloseAction::CloseNow
        } else {
            AutoCloseAction::Pending
        }
    }
}

/// Checks whether the model already delivered a closing reply in the current turn before calling `end_conversation`.
/// In audio mode (`!dive_mode`), requires real emitted PCM audio so an early transcript frame never suppresses actual speech.
pub fn already_spoke_farewell_in_turn(
    turn_transcript: &str,
    turn_audio_bytes: usize,
    dive_mode: bool,
) -> bool {
    let trimmed = turn_transcript.trim();
    if dive_mode {
        return !trimmed.is_empty()
            && (crate::logic::executor::is_goodbye_reply(trimmed)
                || trimmed.split_whitespace().count() >= 2);
    }
    if turn_audio_bytes < 12_000 {
        return false;
    }
    if !trimmed.is_empty()
        && (crate::logic::executor::is_goodbye_reply(trimmed)
            || trimmed.split_whitespace().count() >= 2)
    {
        return true;
    }
    // >= 0.8s of 24kHz PCM16 audio indicates a full spoken utterance even before transcript arrives.
    turn_audio_bytes >= 38_400
}

pub fn end_conversation_tool_response(decision: EndCallDecision) -> &'static str {
    match decision {
        EndCallDecision::DeclinedWithAction => {
            "Pengguna masih meminta aksi di giliran ini, jadi sesi tetap dibuka. Lanjutkan melayani permintaan tersebut."
        }
        EndCallDecision::DeferredForActiveTask => {
            "Masih ada tugas desktop yang sedang berjalan. Jangan tutup dulu; tunggu hasil tugas selesai, sampaikan hasilnya ke pengguna, lalu ucapkan satu salam penutup singkat."
        }
        EndCallDecision::AlreadySpokeFarewell => {
            "Sesi suara akan segera ditutup. Kamu sudah mengucapkan salam penutup, jadi jangan bicara lagi atau mengulang salam."
        }
        EndCallDecision::RequestSingleFarewell => {
            "Sesi suara akan ditutup otomatis setelah kamu selesai bicara. Ucapkan SATU salam penutup singkat yang alami sesuai ucapan dan bahasa pengguna, tanpa mengulang."
        }
    }
}

pub type ToolDispatchFn = Arc<
    dyn Fn(String, serde_json::Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send>>
        + Send
        + Sync,
>;

#[derive(Debug, Clone, PartialEq)]
pub enum GeminiServerEvent {
    SetupComplete,
    AudioPcm24k(Vec<u8>),
    Transcript(String),
    Interrupted,
    TurnComplete,
    ToolCalls(Vec<(String, String, serde_json::Value)>),
    ToolCallCancellation(Vec<String>),
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OpenAiServerEvent {
    AudioDelta24k(Vec<u8>),
    TranscriptDelta(String),
    SpeechStarted,
    FunctionCall {
        call_id: String,
        name: String,
        args: serde_json::Value,
    },
    ResponseDone,
    Error(String),
    Other,
}

pub fn f32_to_pcm16_le(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let v = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn pcm16_le_to_f32(bytes: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let v = i16::from_le_bytes(*pair);
        out.push((v as f32 / 32768.0).clamp(-1.0, 1.0));
    }
    out
}

pub fn resample_linear(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }
    if src_rate == dst_rate {
        return input.to_vec();
    }
    let ratio = dst_rate as f64 / src_rate as f64;
    let out_len = ((input.len() as f64) * ratio).round().max(1.0) as usize;
    let last_idx = input.len() - 1;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) / ratio;
        let idx0 = (src_pos.floor() as usize).min(last_idx);
        let idx1 = (idx0 + 1).min(last_idx);
        let frac = (src_pos - idx0 as f64) as f32;
        out.push(input[idx0] + (input[idx1] - input[idx0]) * frac);
    }
    out
}

fn live_tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "open_app",
            "description": "Focus an already-open Windows application or launch any installed Windows app (Start Menu, AppsFolder, tray-minimized, or LocalAppData apps like Antigravity, ZapFast, Phi Browser, Chrome, VS Code, Discord, Spotify, WhatsApp, Notepad, Explorer). ALWAYS call this FIRST when the user asks to open any application.",
            "parameters": {
                "type": "object",
                "properties": {
                    "app": {
                        "type": "string",
                        "description": "Application name (e.g. 'Antigravity', 'ZapFast', 'Chrome', 'Phi Browser', 'VS Code', 'Spotify')."
                    }
                },
                "required": ["app"]
            }
        }),
        json!({
            "name": "open_tab",
            "description": "Open a website URL or reuse an existing browser tab (e.g. YouTube, WhatsApp Web, Gmail, GitHub, or any URL).",
            "parameters": {
                "type": "object",
                "properties": {
                    "site": { "type": "string", "description": "Site name or domain (e.g. 'youtube', 'whatsapp', 'github')." },
                    "url": { "type": "string", "description": "Optional full URL starting with https://." },
                    "browser": { "type": "string", "description": "Optional target browser (phi, chrome, zen, edge, firefox)." }
                },
                "required": ["site"]
            }
        }),
        json!({
            "name": "browser_tab",
            "description": "List, switch, open or close browser tabs, also while the browser hides its tab bar or sidebar.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["list", "switch", "new", "close", "next", "previous"] },
                    "target": { "type": "string", "description": "switch/close: number from list, or words from the tab title. new: address or search text." }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "list_windows",
            "description": "List all currently visible open Windows applications and their titles.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "focus_window",
            "description": "Bring an already-open visible window to the foreground by app name or title.",
            "parameters": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" }
                },
                "required": ["target"]
            }
        }),
        json!({
            "name": "draw_guide",
            "description": "Draw visual highlight annotations, circles, arrows, underlines, or freehand scribbles on the user's screen without clicking. Set append=true to stack multiple drawings.",
            "parameters": {
                "type": "object",
                "properties": {
                    "target": { "type": "string" },
                    "label": { "type": "string" },
                    "detail": { "type": "string" },
                    "kind": { "type": "string", "description": "rect | circle | pulse | arrow | underline | freehand | text" },
                    "color": { "type": "string", "description": "sky | amber | emerald | rose | white" },
                    "append": { "type": "boolean" },
                    "persistent": { "type": "boolean" },
                    "x": { "type": "integer" },
                    "y": { "type": "integer" },
                    "w": { "type": "integer" },
                    "h": { "type": "integer" },
                    "points": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "x": { "type": "integer" },
                                "y": { "type": "integer" }
                            },
                            "required": ["x", "y"]
                        }
                    }
                }
            }
        }),
        json!({
            "name": "clear_guide",
            "description": "Clear all visual guide overlays currently displayed on the screen.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "act_element",
            "description": "Interact with a UI element by its numeric ID from the latest inspect_screen element table. On action='type', set submit=true to press Enter automatically (recommended for sending chat messages/search so you never accidentally click the voice-note mic button).",
            "parameters": {
                "type": "object",
                "properties": {
                    "id": { "type": "integer" },
                    "action": { "type": "string", "description": "click | double_click | right_click | hover | type | focus | scroll" },
                    "text": { "type": "string" },
                    "clear": { "type": "boolean", "description": "Select-all and clear existing text before typing." },
                    "submit": { "type": "boolean", "description": "Press Enter automatically after typing." },
                    "delta": { "type": "integer" }
                },
                "required": ["id", "action"]
            }
        }),
        json!({
            "name": "click_target",
            "description": "Vision-First action on an on-screen target (buttons, Chrome profile cards, videos, links, text fields, submenus) using Dexter-1 CUDA / Vision grounding or direct normalized screen coordinates (norm_x/norm_y in 0..1000) with the real OS cursor. Use action='hover' to reveal flyout submenus (e.g. model effort Low/Medium/High). On action='type', set submit=true to press Enter automatically.",
            "parameters": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Visual description or text label of the button/option/profile card/field." },
                    "norm_x": { "type": "integer", "description": "Optional normalized X (0..1000) directly from the live screen frame." },
                    "norm_y": { "type": "integer", "description": "Optional normalized Y (0..1000) directly from the live screen frame." },
                    "action": { "type": "string", "description": "click | double_click | triple_click | right_click | hover | type | key | drag | look | wait. look = read a small area up close without changing the app. The result already says whether the click worked, so never click again to verify." },
                    "key": { "type": "string", "description": "For action=key: any shortcut, e.g. 'ctrl+z', 'delete', 'ctrl+shift+s'." },
                    "count": { "type": "integer", "description": "Press the button or shortcut this many times in one call." },
                    "modifiers": { "type": "string", "description": "Keys held during click/drag/scroll: ctrl, shift, alt." },
                    "to_norm_x": { "type": "integer", "description": "For action=drag: destination X (0..1000)." },
                    "to_norm_y": { "type": "integer", "description": "For action=drag: destination Y (0..1000)." },
                    "on_closeup": { "type": "boolean", "description": "true when norm_x/norm_y were read from the last action=look image." },
                    "repeat": { "type": "boolean", "description": "true only when the user wants the same button pressed again." },
                    "until": { "type": "string", "description": "For action=wait: stable | change." },
                    "text": { "type": "string" },
                    "clear": { "type": "boolean", "description": "Select-all and clear existing text before typing." },
                    "submit": { "type": "boolean", "description": "Press Enter automatically after typing." }
                }
            }
        }),
        json!({
            "name": "instant_action",
            "description": "Run a fast desktop command without multi-step planning (scroll, scroll_up, scroll_down, scroll_left, scroll_right, maximize, full_screen, minimize, restore, next_tab, prev_tab, new_tab, close_tab, zoom_in, zoom_out, zoom_reset, back, forward, reload, find, repeat, stop).",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string" },
                    "dir": { "type": "string", "description": "Optional scroll direction: up | down | left | right" },
                    "pages": { "type": "number" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "inspect_screen",
            "description": "Inspect the current screen frame and UI element table to understand what the user is looking at.",
            "parameters": {
                "type": "object",
                "properties": {
                    "question": { "type": "string" },
                    "include_elements": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "delegate_task",
            "description": "Delegate a complex multi-step task (file/folder operations, downloads, web search, calendar, quizzes, or fallback app launch) to SelaBar's main agent.",
            "parameters": {
                "type": "object",
                "properties": {
                    "task": { "type": "string" }
                },
                "required": ["task"]
            }
        }),
        json!({
            "name": "end_conversation",
            "description": "End the live voice session ONLY when the user clearly says goodbye, thanks with no remaining request, or says they are done talking (e.g. 'makasih', 'terima kasih', 'udah itu aja', 'cukup', 'selesai', 'dadah', 'bye', 'goodbye', 'thanks', 'that's all', 'nothing else'). NEVER call this if the user asks for any action, asks a question, closes a tab/app, stops/pauses music, tells you to thank/message someone else, or produces noise/unclear speech. Call this tool BEFORE speaking your single brief closing reply.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
    ]
}

fn hybrid_live_tool_defs() -> Vec<Value> {
    vec![
        json!({
            "name": "run_desktop_task",
            "description": "Execute ANY computer, app, browser, profile selection, YouTube, click, type, scroll, zoom, screen-reading, visual-guide drawing, file, calendar, reminder, weather, or web task using SelaBar's full Router + Dexter-1 CUDA desktop agent. Pass ONLY the user's current turn instruction verbatim and clearly.",
            "parameters": {
                "type": "object",
                "properties": {
                    "task": {
                        "type": "string",
                        "description": "The exact, clear action requested by the user in this turn only (e.g. 'buka zapfast', 'pilih profil zacky di Chrome', 'klik video paling atas di YouTube', 'lingkari bagian jantung di gambar'). Do NOT include already-completed previous turns."
                    }
                },
                "required": ["task"]
            }
        }),
        json!({
            "name": "clear_guide",
            "description": "Immediately clear all visual guide annotations or scribbles currently shown on the screen.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "name": "end_conversation",
            "description": "End the live voice session ONLY when the user clearly says goodbye, thanks with no remaining request, or says they are done talking (e.g. 'makasih', 'terima kasih', 'udah itu aja', 'cukup', 'selesai', 'dadah', 'bye', 'goodbye', 'thanks', 'that's all', 'nothing else'). NEVER call this if the user asks for any action, asks a question, closes a tab/app, stops/pauses music, tells you to thank/message someone else, or produces noise/unclear speech. Call this tool BEFORE speaking your single brief closing reply.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
    ]
}

/// Converts tool definitions into strict Gemini `FunctionDeclaration` JSON:
/// omits `parameters` on zero-argument functions because Gemini rejects `type: "object"` with empty `properties: {}`.
fn gemini_function_declarations(hybrid: bool) -> Vec<Value> {
    let defs = if hybrid {
        hybrid_live_tool_defs()
    } else {
        live_tool_defs()
    };
    defs.into_iter()
        .map(|mut t| {
            let empty_props = t
                .get("parameters")
                .and_then(|p| p.get("properties"))
                .and_then(|p| p.as_object())
                .is_some_and(|m| m.is_empty());
            if empty_props {
                if let Some(obj) = t.as_object_mut() {
                    obj.remove("parameters");
                }
            }
            t
        })
        .collect()
}

fn openai_realtime_tools(hybrid: bool) -> Vec<Value> {
    let defs = if hybrid {
        hybrid_live_tool_defs()
    } else {
        live_tool_defs()
    };
    defs.into_iter()
        .map(|t| {
            json!({
                "type": "function",
                "name": t["name"],
                "description": t["description"],
                "parameters": t["parameters"],
            })
        })
        .collect()
}

pub fn build_live_system_prompt(store: &StoreManager) -> String {
    let settings = store.get_settings();
    let dive = settings.dive_mode;
    let hybrid = settings.realtime_use_router_executor;
    let mut prompt = String::from(if hybrid && dive {
        "Kamu adalah antarmuka suara real-time SelaBar DIVE (mode Hybrid).\n\
         Aturan MUTLAK:\n\
         - SEMUA perintah aksi komputer/desktop (buka app seperti ZapFast/Phi/Chrome/VS Code, buka/cari/putar YouTube, klik, ketik, scroll, baca layar, coret panduan, kuis, file, kalender) WAJIB langsung panggil `run_desktop_task(task=\"...\")` berisi HANYA perintah giliran TERAKHIR ini (jangan mengulang perintah lama yang sudah selesai!).\n\
         - Jangan pernah menolak atau bilang aplikasi tidak ditemukan sebelum memanggil `run_desktop_task`.\n\
         - JUJUR: jangan pernah bilang \"sedang dikerjakan\" atau \"sudah\" kalau di giliran ini kamu belum memanggil `run_desktop_task` dan menerima hasilnya. Belum dipanggil = panggil dulu, baru bicara.\n\
         - Setelah `run_desktop_task` selesai, jawab super singkat (3-8 kata bahasa Indonesia polos tanpa markdown/emoji)."
    } else if hybrid {
        "Kamu adalah antarmuka suara real-time (STT + TTS) untuk asisten desktop SelaBar (mode Hybrid).\n\
         Aturan MUTLAK:\n\
         - Untuk sapaan, obrolan ringan, atau pertanyaan pengetahuan umum singkat yang TIDAK menyentuh komputer/layar/internet real-time: jawab langsung secara alami dan singkat (1-2 kalimat bahasa Indonesia polos tanpa markdown/emoji).\n\
         - Untuk SEMUA perintah aksi komputer/desktop (membuka aplikasi apa pun seperti ZapFast/Phi/Chrome/Antigravity/Spotify/WhatsApp, membuka atau mencari di YouTube/browser, klik tombol/video/menu, ketik, scroll, zoom, melihat/membaca layar, mencoret/melingkari panduan di layar, mencari/membaca file, kalender, tugas, pengingat, cuaca, atau web search): WAJIB langsung panggil `run_desktop_task(task=\"...\")`! Kirim HANYA perintah terbaru dari pengguna pada giliran ini (JANGAN menggabungkan ulang perintah lama yang sudah selesai).\n\
         - DILARANG mengaku aplikasi tidak terdeteksi atau tidak bisa mengakses komputer sebelum memanggil `run_desktop_task` — executor SelaBar yang punya akses lengkap ke Windows dan Dexter-1!\n\
         - JUJUR: jangan pernah bilang \"sedang dikerjakan\" atau \"sudah\" kalau di giliran ini kamu belum memanggil `run_desktop_task` dan menerima hasilnya. Belum dipanggil = panggil dulu, baru bicara.\n\
         - Setelah `run_desktop_task` mengembalikan hasil, sampaikan ringkasannya secara alami dalam 1 kalimat bahasa Indonesia."
    } else if dive {
        "Kamu adalah SelaBar DIVE Live — asisten suara + kontrol desktop Vision-First super cepat di Windows.\n\
         Aturan MUTLAK:\n\
         - BUKA APLIKASI: Untuk membuka atau beralih ke aplikasi Windows apa pun (seperti Antigravity, ZapFast, Phi Browser, Chrome, VS Code, Discord, Spotify, WhatsApp, Explorer, Notepad), WAJIB langsung panggil `open_app(app=\"<nama aplikasi>\")`! JANGAN mencari ikon di layar dengan `click_target` dan JANGAN bilang tidak ditemukan atau menawarkan pencarian Google sebelum memanggil `open_app`.\n\
         - BUKA SITUS WEB: pakai `open_tab(site=\"...\")`. LIHAT / PINDAH / TAMBAH / TUTUP TAB: pakai `browser_tab`, juga saat tabnya tidak kelihatan.\n\
         - MENGETIK & KIRIM PESAN CHAT (ZapFast/WhatsApp/Antigravity/Telegram/Discord): WAJIB pakai `submit=true` pada `click_target(action=\"type\", ..., submit=true)` atau `act_element(id=..., action=\"type\", ..., submit=true)` agar langsung menekan Enter! JANGAN PERNAH mengklik ikon kanan bawah jika teks belum tampak di kotak ketik (karena ikon itu adalah tombol Mikrofon / pesan suara!). Jika hasilnya `[belum terlihat perubahan]`, panggil `inspect_screen(include_elements=true)` lalu `act_element` ke elemen `Edit` yang tepat.\n\
         - SUBMENU / GANTI MODEL / EFFORT (mis. Antigravity Hydrogen Low): Jika klik sekali pada nama model menutup menu dengan effort default (Medium), buka menu lagi lalu gunakan `click_target(action=\"hover\", ...)` di baris model/panah `>` untuk membuka submenu effort, atau pakai `delegate_task` bila butuh beberapa langkah presisi.\n\
         - SATU KLIK CUKUP: `[layar berubah ...]` berarti klik BERHASIL, jangan diklik lagi untuk memastikan dan jangan zoom (pakai `action=\"look\"` untuk teks kecil). Jika `[belum terlihat perubahan]`, lihat layar dulu lalu panggil `inspect_screen(include_elements=true)` atau `delegate_task`! Jika kuis sudah disubmit / menampilkan halaman skor/review (Wayground/Quizizz), BERHENTI segera!\n\
         - Jalankan HANYA perintah terbaru pada giliran ini; jawab super singkat (maks 1 kalimat pendek / 3-8 kata) bahasa Indonesia polos tanpa markdown/emoji.\n\
         - Gunakan `draw_guide` untuk menunjuk/melingkari/mencoret tanpa klik; gunakan `delegate_task` untuk pencarian email Gmail kompleks, ganti model bertingkat, folder/file, web search, kalender, atau kuis panjang."
    } else {
        "Kamu adalah SelaBar, asisten suara live real-time Vision-First yang berjalan langsung di Windows milik pengguna.\n\
         Aturan bicara & aksi:\n\
         - Jawab secara alami, ramah, singkat (1-2 kalimat) dalam bahasa Indonesia polos tanpa markdown, emoji, simbol khusus, atau URL panjang.\n\
         - Fokus HANYA pada perintah terbaru pengguna di giliran ini — jangan mengulang aksi atau pencarian dari giliran sebelumnya yang sudah tampil di layar.\n\
         - BUKA APLIKASI (WAJIB `open_app`): Untuk membuka atau memfokuskan aplikasi Windows apa pun (termasuk Antigravity, ZapFast, Phi Browser, Chrome, VS Code, Discord, Spotify, WhatsApp, Notepad, Explorer), WAJIB langsung panggil `open_app(app=\"<nama aplikasi>\")`! DILARANG mencari aplikasi lokal memakai `click_target` di layar, dan DILARANG menawarkan pencarian Google untuk membuka aplikasi.\n\
         - BUKA SITUS / WEBSITE: panggil `open_tab(site=\"...\")`. LIHAT / PINDAH / TAMBAH / TUTUP TAB: `browser_tab`, juga saat tabnya tidak kelihatan.\n\
         - MENGETIK & KIRIM PESAN CHAT (WAJIB!): Saat mengirim pesan di ZapFast, WhatsApp, Antigravity, Telegram, atau Discord: WAJIB pakai `submit=true` pada `click_target(action=\"type\", ..., submit=true)` (isi `norm_x`/`norm_y` tepat di kotak ketik atau pakai `inspect_screen(include_elements=true)` lalu `act_element(id=..., action=\"type\", text=\"...\", submit=true)`). DILARANG KERAS mengklik tombol kanan bawah sebelum teks benar-benar tampil di kotak ketik — saat kotak kosong, tombol kanan bawah adalah tombol Mikrofon (pesan suara)! Jika hasil `type` menyebut teks belum terlihat masuk, pakai `inspect_screen(include_elements=true)` lalu `act_element` ke elemen `Edit`.\n\
         - SATU KLIK CUKUP: `[layar berubah ...]` berarti klik BERHASIL, jangan diklik lagi untuk memastikan dan jangan zoom (pakai `action=\"look\"` untuk teks kecil).\n\
         - MENGEDIT di aplikasi (dokumen, desain, video): langsung panggil `delegate_task` sekali dengan perintah lengkapnya.\n\
         - CARI EMAIL GMAIL / SUBMENU MODEL ANTIGRAVITY / KUIS: Untuk membuka email spesifik di Gmail, mengganti model + effort bertingkat di Antigravity (mis. Hydrogen Low dengan `action=\"hover\"` pada submenu), atau mengerjakan kuis panjang, jika 1 klik langsung belum berhasil JANGAN mengulang-ulang `click_target` — segera panggil `delegate_task` agar agen Vision penuh SelaBar menuntaskannya dalam sekali jalan! Dan jika kuis sudah disubmit / menampilkan halaman hasil atau review (Wayground/Quizizz), langsung BERHENTI.\n\
         - Jika pengguna minta dijelaskan/ditunjukkan/dicoret di layar, langsung pakai `draw_guide` tanpa mengklik."
    });

    let soul_raw = store.read_soul_md();
    prompt.push_str(
        "\n- AKHIRI SESI (`end_conversation`): HANYA jika pengguna jelas berpamitan atau menutup percakapan TANPA permintaan/pertanyaan lanjutan (mis. \"makasih\", \"terima kasih\", \"udah itu aja\", \"cukup\", \"selesai\", \"dadah\", \"bye\", \"goodbye\", \"thanks\", \"that's all\"), panggil `end_conversation()` DULU, lalu ucapkan SATU salam penutup singkat yang sesuai ucapan & bahasanya (jangan bicara dua kali). DILARANG memanggil `end_conversation` jika ada perintah atau pertanyaan (mis. \"makasih, sekarang buka youtube\", \"tutup tab ini\", \"matikan musiknya\", \"stop lagunya\", \"udah belum?\", \"bilang makasih ke Budi di WhatsApp\") atau suara tidak jelas/noise.",
    );
    let soul_trimmed = soul_raw.trim();
    if !soul_trimmed.is_empty() {
        prompt.push_str("\n\n<soul>\n");
        let clipped: String = soul_trimmed.chars().take(3000).collect();
        prompt.push_str(&clipped);
        prompt.push_str("\n</soul>");
    }

    let mem_block = crate::logic::memory::prompt_block(store);
    let mem_trimmed = mem_block.trim();
    if !mem_trimmed.is_empty() {
        prompt.push_str("\n\n");
        let clipped: String = mem_trimmed.chars().take(2000).collect();
        prompt.push_str(&clipped);
    }

    prompt
}

pub fn build_gemini_setup_json(model: &str, voice_name: &str, system_prompt: &str) -> Value {
    build_gemini_setup_json_ext(model, voice_name, system_prompt, false)
}

pub fn build_gemini_setup_json_ext(
    model: &str,
    voice_name: &str,
    system_prompt: &str,
    hybrid: bool,
) -> Value {
    let model_clean = model.trim();
    let model_full = if model_clean.is_empty() {
        format!("models/{DEFAULT_GEMINI_LIVE_MODEL}")
    } else if model_clean.starts_with("models/") {
        model_clean.to_string()
    } else {
        format!("models/{model_clean}")
    };
    let voice = if voice_name.trim().is_empty() {
        DEFAULT_GEMINI_VOICE_NAME
    } else {
        voice_name.trim()
    };

    json!({
        "setup": {
            "model": model_full,
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": voice
                        }
                    }
                }
            },
            "systemInstruction": {
                "parts": [{ "text": system_prompt }]
            },
            "outputAudioTranscription": {},
            "tools": [{
                "functionDeclarations": gemini_function_declarations(hybrid)
            }]
        }
    })
}

pub fn build_gemini_audio_chunk_json(pcm16_16k: &[u8]) -> Value {
    json!({
        "realtimeInput": {
            "mediaChunks": [{
                "mimeType": "audio/pcm;rate=16000",
                "data": BASE64.encode(pcm16_16k)
            }]
        }
    })
}

pub fn build_gemini_image_chunk_json(jpeg: &[u8]) -> Value {
    json!({
        "realtimeInput": {
            "mediaChunks": [{
                "mimeType": "image/jpeg",
                "data": BASE64.encode(jpeg)
            }]
        }
    })
}

pub fn build_gemini_tool_response_json(call_id: &str, name: &str, output: &str) -> Value {
    json!({
        "toolResponse": {
            "functionResponses": [{
                "id": call_id,
                "name": name,
                "response": {
                    "output": output
                }
            }]
        }
    })
}

pub fn build_gemini_client_text_json(text: &str) -> Value {
    json!({
        "clientContent": {
            "turns": [{
                "role": "user",
                "parts": [{ "text": text }]
            }],
            "turnComplete": true
        }
    })
}

pub fn is_transient_live_ws_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    if low.contains("401")
        || low.contains("403")
        || low.contains("404")
        || low.contains("invalid api key")
        || low.contains("permission denied")
        || low.contains("quota")
    {
        return false;
    }
    low.contains("10060")
        || low.contains("10054")
        || low.contains("10053")
        || low.contains("10058")
        || low.contains("timed out")
        || low.contains("did not properly respond")
        || low.contains("failed to respond")
        || low.contains("forcibly closed")
        || low.contains("connection reset")
        || low.contains("connection closed")
        || low.contains("connectionclosed")
        || low.contains("already closed")
        || low.contains("alreadyclosed")
        || low.contains("broken pipe")
        || low.contains("unexpected eof")
        || low.contains("eof")
        || low.contains("io error")
        || low.contains("ws_close")
}

pub fn format_live_error_friendly(raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("10060") || low.contains("did not properly respond") || low.contains("timed out") {
        return "Koneksi Live Voice timeout — coba aktifkan lagi.".to_string();
    }
    if low.contains("10054") || low.contains("10053") || low.contains("forcibly closed") || low.contains("connection reset") {
        return "Koneksi Live Voice terputus dari server — coba aktifkan lagi.".to_string();
    }
    if low.contains("401") || low.contains("403") || low.contains("invalid api key") {
        return "API Key ditolak (401/403). Periksa API Key di Pengaturan -> Asisten.".to_string();
    }
    if low.contains("429") || low.contains("quota") {
        return "Kuota Live API sedang penuh (429). Coba lagi sebentar lagi.".to_string();
    }
    if low.contains("404") {
        return "Model Live Voice tidak tersedia (404). Cek pilihan model di Pengaturan.".to_string();
    }
    let clean = raw.trim();
    if clean.chars().count() > 110 {
        let mut s: String = clean.chars().take(107).collect();
        s.push('…');
        s
    } else {
        clean.to_string()
    }
}

fn clip_dive_pill_text(raw: &str, max_chars: usize) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let prefix: String = line.chars().take(max_chars).collect();
    if let Some(sp) = prefix.rfind(' ') {
        if sp >= max_chars / 2 {
            return format!("{}…", prefix[..sp].trim_end());
        }
    }
    format!("{}…", prefix.trim_end())
}

fn parse_gemini_server_events(raw: &str) -> Vec<GeminiServerEvent> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return vec![GeminiServerEvent::Other];
    };
    let mut events = Vec::new();

    if v.get("setupComplete").is_some() {
        events.push(GeminiServerEvent::SetupComplete);
    }

    if let Some(calls_arr) = v
        .get("toolCall")
        .and_then(|tc| tc.get("functionCalls"))
        .and_then(|fc| fc.as_array())
    {
        let mut calls = Vec::with_capacity(calls_arr.len());
        for c in calls_arr {
            let id = c
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let name = c
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let args = c.get("args").cloned().unwrap_or_else(|| json!({}));
            if !name.is_empty() {
                calls.push((id, name, args));
            }
        }
        if !calls.is_empty() {
            events.push(GeminiServerEvent::ToolCalls(calls));
        }
    }

    if let Some(cancel_arr) = v
        .get("toolCallCancellation")
        .and_then(|tc| tc.get("ids"))
        .and_then(|ids| ids.as_array())
    {
        let ids: Vec<String> = cancel_arr
            .iter()
            .filter_map(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        if !ids.is_empty() {
            events.push(GeminiServerEvent::ToolCallCancellation(ids));
        }
    }

    if let Some(sc) = v.get("serverContent") {
        if sc
            .get("interrupted")
            .and_then(|b| b.as_bool())
            .unwrap_or(false)
        {
            events.push(GeminiServerEvent::Interrupted);
        }

        if let Some(parts) = sc
            .get("modelTurn")
            .and_then(|mt| mt.get("parts"))
            .and_then(|p| p.as_array())
        {
            for part in parts {
                if let Some(inline) = part.get("inlineData") {
                    let mime = inline
                        .get("mimeType")
                        .and_then(|m| m.as_str())
                        .unwrap_or("");
                    if mime.starts_with("audio/") {
                        if let Some(data_b64) = inline.get("data").and_then(|d| d.as_str()) {
                            if let Ok(pcm) = BASE64.decode(data_b64) {
                                if !pcm.is_empty() {
                                    events.push(GeminiServerEvent::AudioPcm24k(pcm));
                                }
                            }
                        }
                    }
                }
                // Skip Gemini native-audio internal reasoning parts so thoughts never leak into UI or farewell detection.
                let is_thought = part
                    .get("thought")
                    .and_then(|b| b.as_bool())
                    .unwrap_or(false);
                if !is_thought {
                    if let Some(txt) = part.get("text").and_then(|t| t.as_str()) {
                        if !txt.is_empty() {
                            events.push(GeminiServerEvent::Transcript(txt.to_string()));
                        }
                    }
                }
            }
        }

        if let Some(txt) = sc
            .get("outputTranscription")
            .and_then(|ot| ot.get("text"))
            .and_then(|t| t.as_str())
        {
            if !txt.is_empty() {
                events.push(GeminiServerEvent::Transcript(txt.to_string()));
            }
        }

        if sc
            .get("turnComplete")
            .and_then(|b| b.as_bool())
            .unwrap_or(false)
        {
            events.push(GeminiServerEvent::TurnComplete);
        }
    }

    if events.is_empty() {
        events.push(GeminiServerEvent::Other);
    }
    events
}

pub fn parse_gemini_server_message(raw: &str) -> GeminiServerEvent {
    parse_gemini_server_events(raw)
        .into_iter()
        .next()
        .unwrap_or(GeminiServerEvent::Other)
}

pub fn build_openai_session_update_json(voice_name: &str, system_prompt: &str) -> Value {
    build_openai_session_update_json_ext(voice_name, system_prompt, false)
}

pub fn build_openai_session_update_json_ext(
    voice_name: &str,
    system_prompt: &str,
    hybrid: bool,
) -> Value {
    let voice = if voice_name.trim().is_empty() {
        DEFAULT_OPENAI_VOICE_NAME
    } else {
        voice_name.trim()
    };
    json!({
        "type": "session.update",
        "session": {
            "modalities": ["audio", "text"],
            "instructions": system_prompt,
            "voice": voice,
            "input_audio_format": "pcm16",
            "output_audio_format": "pcm16",
            "turn_detection": {
                "type": "server_vad",
                "threshold": 0.5,
                "prefix_padding_ms": 300,
                "silence_duration_ms": 600
            },
            "tools": openai_realtime_tools(hybrid),
            "tool_choice": "auto"
        }
    })
}

pub fn build_openai_audio_append_json(pcm16_24k: &[u8]) -> Value {
    json!({
        "type": "input_audio_buffer.append",
        "audio": BASE64.encode(pcm16_24k)
    })
}

pub fn build_openai_tool_output_json(call_id: &str, output: &str) -> Value {
    json!({
        "type": "conversation.item.create",
        "item": {
            "type": "function_call_output",
            "call_id": call_id,
            "output": output
        }
    })
}

pub fn parse_openai_server_event(raw: &str) -> OpenAiServerEvent {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return OpenAiServerEvent::Other;
    };
    let ev_type = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match ev_type {
        "response.audio.delta" => {
            if let Some(b64) = v.get("delta").and_then(|d| d.as_str()) {
                if let Ok(pcm) = BASE64.decode(b64) {
                    if !pcm.is_empty() {
                        return OpenAiServerEvent::AudioDelta24k(pcm);
                    }
                }
            }
            OpenAiServerEvent::Other
        }
        "response.audio_transcript.delta" | "response.text.delta" => {
            if let Some(delta) = v.get("delta").and_then(|d| d.as_str()) {
                if !delta.is_empty() {
                    return OpenAiServerEvent::TranscriptDelta(delta.to_string());
                }
            }
            OpenAiServerEvent::Other
        }
        "input_audio_buffer.speech_started" => OpenAiServerEvent::SpeechStarted,
        "response.function_call_arguments.done" => {
            let call_id = v
                .get("call_id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let name = v
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let args = match v.get("arguments") {
                Some(Value::String(s)) => {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({}))
                }
                Some(other) => other.clone(),
                None => json!({}),
            };
            OpenAiServerEvent::FunctionCall {
                call_id,
                name,
                args,
            }
        }
        "response.done" => OpenAiServerEvent::ResponseDone,
        "error" => {
            let msg = v
                .get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| raw.to_string());
            OpenAiServerEvent::Error(msg)
        }
        _ => OpenAiServerEvent::Other,
    }
}

pub fn build_gemini_live_ws_url(api_key: &str) -> String {
    format!(
        "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key={}",
        api_key.trim()
    )
}

pub fn normalize_gemini_live_model(raw: &str) -> String {
    let m = raw.trim();
    if m.is_empty()
        || m.eq_ignore_ascii_case("gemini-2.5-flash-native-audio-preview-09-2025")
        || m.to_ascii_lowercase().starts_with("gpt-")
    {
        DEFAULT_GEMINI_LIVE_MODEL.to_string()
    } else {
        m.to_string()
    }
}
fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn append_transcript_capped(buf: &mut String, delta: &str) {
    buf.push_str(delta);
    let count = buf.chars().count();
    if count > MAX_TRANSCRIPT_CHARS {
        let drop_n = count - MAX_TRANSCRIPT_CHARS;
        if let Some((byte_idx, _)) = buf.char_indices().nth(drop_n) {
            buf.drain(..byte_idx);
        }
    }
}

struct PlaybackState {
    ring: Arc<Mutex<VecDeque<f32>>>,
    is_playing: Arc<AtomicBool>,
    last_audio_ms: Arc<AtomicU64>,
    pos: f64,
    prev_sample: f32,
}

impl PlaybackState {
    fn next_sample(&mut self, src_step: f64) -> f32 {
        let mut guard = match self.ring.lock() {
            Ok(g) => g,
            Err(e) => e.into_inner(),
        };
        if guard.is_empty() {
            self.is_playing.store(false, Ordering::Relaxed);
            self.pos = 0.0;
            self.prev_sample = 0.0;
            return 0.0;
        }
        self.is_playing.store(true, Ordering::Relaxed);
        self.last_audio_ms.store(now_epoch_ms(), Ordering::Relaxed);

        let s0 = guard.front().copied().unwrap_or(0.0);
        let s1 = guard.get(1).copied().unwrap_or(s0);
        let frac = self.pos as f32;
        let out = s0 + (s1 - s0) * frac;
        self.prev_sample = out;

        self.pos += src_step;
        let advance = self.pos.floor() as usize;
        self.pos -= advance as f64;
        for _ in 0..advance {
            if guard.pop_front().is_none() {
                break;
            }
        }
        out
    }
}

fn open_playback_stream(
    ring: Arc<Mutex<VecDeque<f32>>>,
    is_playing: Arc<AtomicBool>,
    last_audio_ms: Arc<AtomicU64>,
) -> Result<Stream, String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "Perangkat output audio tidak ditemukan.".to_string())?;
    let config = device
        .default_output_config()
        .map_err(|e| format!("Gagal membaca konfigurasi output audio: {e}"))?;

    let out_rate = config.sample_rate().0;
    let channels = config.channels().max(1) as usize;
    let src_step = PLAYBACK_SRC_RATE as f64 / out_rate.max(1) as f64;
    let err_fn = |err| eprintln!("[RealtimeLive] output audio error: {err}");

    let mut state = PlaybackState {
        ring,
        is_playing,
        last_audio_ms,
        pos: 0.0,
        prev_sample: 0.0,
    };

    let stream = match config.sample_format() {
        SampleFormat::F32 => device.build_output_stream(
            &config.into(),
            move |data: &mut [f32], _| {
                for frame in data.chunks_mut(channels) {
                    let s = state.next_sample(src_step);
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::I16 => device.build_output_stream(
            &config.into(),
            move |data: &mut [i16], _| {
                for frame in data.chunks_mut(channels) {
                    let s = (state.next_sample(src_step).clamp(-1.0, 1.0) * 32767.0) as i16;
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_fn,
            None,
        ),
        SampleFormat::U16 => device.build_output_stream(
            &config.into(),
            move |data: &mut [u16], _| {
                for frame in data.chunks_mut(channels) {
                    let s = ((state.next_sample(src_step).clamp(-1.0, 1.0) + 1.0) * 32767.5) as u16;
                    for ch in frame.iter_mut() {
                        *ch = s;
                    }
                }
            },
            err_fn,
            None,
        ),
        fmt => return Err(format!("Format output audio tidak didukung: {fmt:?}")),
    }
    .map_err(|e| format!("Gagal membuka stream output audio: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("Gagal memulai output audio: {e}"))?;
    Ok(stream)
}

fn push_playback_pcm24k(
    ring: &Arc<Mutex<VecDeque<f32>>>,
    is_playing: &Arc<AtomicBool>,
    last_audio_ms: &Arc<AtomicU64>,
    pcm_bytes: &[u8],
) {
    let samples = pcm16_le_to_f32(pcm_bytes);
    if samples.is_empty() {
        return;
    }
    if let Ok(mut guard) = ring.lock() {
        let excess = (guard.len() + samples.len()).saturating_sub(MAX_PLAYBACK_SAMPLES);
        for _ in 0..excess {
            guard.pop_front();
        }
        guard.extend(samples);
    }
    is_playing.store(true, Ordering::Relaxed);
    last_audio_ms.store(now_epoch_ms(), Ordering::Relaxed);
}

fn connect_wss(
    host: &str,
    port: u16,
    url: &str,
    extra_headers: &[(&str, &str)],
) -> Result<(WebSocket<TlsStream<TcpStream>>, Option<TcpStream>), String> {
    let addr = format!("{host}:{port}")
        .to_socket_addrs()
        .map_err(|e| format!("Gagal resolve {host}: {e}"))?
        .next()
        .ok_or_else(|| format!("Alamat {host} tidak ditemukan."))?;

    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(8))
        .map_err(|e| format!("Gagal terhubung ke {host}: {e}"))?;
    let _ = tcp.set_nodelay(true);
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(5)));
    let tcp_handle = tcp.try_clone().ok();

    let tls = TlsConnector::new().map_err(|e| format!("Gagal inisialisasi TLS: {e}"))?;
    let tls_stream = tls
        .connect(host, tcp)
        .map_err(|e| format!("TLS handshake gagal ke {host}: {e}"))?;

    let mut req = url
        .into_client_request()
        .map_err(|e| format!("Gagal membuat request WebSocket: {e}"))?;
    for &(k, v) in extra_headers {
        if let (Ok(hk), Ok(hv)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            req.headers_mut().insert(hk, hv);
        }
    }

    let (ws, _resp) =
        tungstenite::client(req, tls_stream).map_err(|e| format!("WebSocket handshake gagal: {e}"))?;
    let _ = ws
        .get_ref()
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(15)));
    let _ = ws
        .get_ref()
        .get_ref()
        .set_write_timeout(Some(Duration::from_secs(6)));
    Ok((ws, tcp_handle))
}

#[allow(clippy::too_many_arguments)]
fn open_live_ws_and_setup(
    is_openai: bool,
    provider: &str,
    api_key: &str,
    model: &str,
    voice_name: &str,
    system_prompt: &str,
    hybrid_router: bool,
    send_screen: bool,
    active_tcp: &Arc<Mutex<Option<TcpStream>>>,
    is_reconnect: bool,
) -> Result<WebSocket<TlsStream<TcpStream>>, String> {
    let (mut ws, tcp_handle) = if is_openai {
        let url = format!("wss://api.openai.com/v1/realtime?model={model}");
        let auth = format!("Bearer {}", api_key.trim());
        connect_wss(
            "api.openai.com",
            443,
            &url,
            &[
                ("Authorization", &auth),
                ("OpenAI-Beta", "realtime=v1"),
            ],
        )?
    } else {
        let url = build_gemini_live_ws_url(api_key);
        connect_wss("generativelanguage.googleapis.com", 443, &url, &[])?
    };
    if let Ok(mut guard) = active_tcp.lock() {
        *guard = tcp_handle;
    }

    let setup_msg = if is_openai {
        build_openai_session_update_json_ext(voice_name, system_prompt, hybrid_router)
    } else {
        build_gemini_setup_json_ext(model, voice_name, system_prompt, hybrid_router)
    };
    crate::backend::logfile::append(&format!(
        "[live] {} provider={} model={} hybrid={} send_screen={}",
        if is_reconnect {
            "session_reconnect"
        } else {
            "session_start"
        },
        provider,
        model,
        hybrid_router,
        send_screen
    ));
    ws.send(Message::Text(setup_msg.to_string().into()))
        .map_err(|e| format!("Gagal mengirim setup Live Voice: {e}"))?;
    Ok(ws)
}

fn send_summary_after_reconnect(
    ws: &mut WebSocket<TlsStream<TcpStream>>,
    is_openai: bool,
    summary: &str,
) -> Result<(), String> {
    let trimmed: String = summary.trim().chars().take(600).collect();
    if trimmed.is_empty() {
        return Ok(());
    }
    let prompt = format!(
        "Tugas desktop yang baru saja dijalankan sudah selesai dengan hasil berikut:\n{}\n\nSampaikan hasil ini secara alami dan singkat dalam 1 kalimat bahasa Indonesia kepada pengguna.",
        trimmed
    );
    if is_openai {
        let item = json!({
            "type": "conversation.item.create",
            "item": {
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": prompt }]
            }
        });
        ws.send(Message::Text(item.to_string().into()))
            .map_err(|e| format!("Gagal mengirim ringkasan pasca-reconnect: {e}"))?;
        ws.send(Message::Text(
            json!({ "type": "response.create" }).to_string().into(),
        ))
        .map_err(|e| format!("Gagal memicu respons pasca-reconnect: {e}"))?;
    } else {
        let msg = build_gemini_client_text_json(&prompt);
        ws.send(Message::Text(msg.to_string().into()))
            .map_err(|e| format!("Gagal mengirim ringkasan Gemini pasca-reconnect: {e}"))?;
    }
    Ok(())
}

fn is_visual_live_tool(name: &str) -> bool {
    matches!(
        name,
        "open_app"
            | "open_tab"
            | "browser_tab"
            | "focus_window"
            | "click_target"
            | "act_element"
            | "instant_action"
            | "draw_guide"
            | "clear_guide"
            | "delegate_task"
    )
}

fn spawn_screen_watcher(
    svc: &BackendServices,
    tx: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
) {
    let screen_ring = Arc::clone(&svc.screen_ring);
    svc.rt.spawn(async move {
        let notify = screen_ring.changed_notify();
        let mut last_seq = 0u64;
        let mut last_sent = Instant::now()
            .checked_sub(Duration::from_millis(SCREEN_FRAME_MIN_INTERVAL_MS))
            .unwrap_or_else(Instant::now);

        if let Some(frame) = screen_ring.latest_frame() {
            if !frame.jpeg_bytes.is_empty() {
                last_seq = frame.seq;
                last_sent = Instant::now();
                let _ = tx.try_send(frame.jpeg_bytes);
            }
        }

        while !stop.load(Ordering::Relaxed) {
            let wait_ms = if last_sent.elapsed() < Duration::from_millis(SCREEN_FRAME_MIN_INTERVAL_MS) {
                let rem = Duration::from_millis(SCREEN_FRAME_MIN_INTERVAL_MS)
                    .saturating_sub(last_sent.elapsed());
                rem.max(Duration::from_millis(40))
            } else {
                Duration::from_millis(400)
            };
            let _ = tokio::time::timeout(wait_ms, notify.notified()).await;
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if last_sent.elapsed() < Duration::from_millis(SCREEN_FRAME_MIN_INTERVAL_MS) {
                continue;
            }
            // Always check latest_frame seq even after timeout so frames that arrived
            // during the 800ms throttle window are NEVER dropped.
            if let Some(frame) = screen_ring.latest_frame() {
                if frame.seq != last_seq && !frame.jpeg_bytes.is_empty() {
                    last_seq = frame.seq;
                    last_sent = Instant::now();
                    let _ = tx.try_send(frame.jpeg_bytes);
                }
            }
        }
    });
}

fn emit_state(ui: &crate::events::UiSender, active: bool, provider: &str, status: &str, transcript: &str) {
    ui.send(UiEvent::RealtimeLiveState {
        active,
        provider: provider.to_string(),
        status: status.to_string(),
        transcript: transcript.to_string(),
    });
}

fn format_live_tool_status(name: &str, args: &Value) -> String {
    let detail = match name {
        "run_desktop_task" | "delegate_task" => args
            .get("task")
            .or_else(|| args.get("prompt"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().chars().take(42).collect::<String>())
            .unwrap_or_default(),
        "open_app" => args
            .get("app")
            .or_else(|| args.get("name"))
            .and_then(|v| v.as_str())
            .map(|s| format!("buka {}", s.trim()))
            .unwrap_or_default(),
        "open_tab" => args
            .get("site")
            .or_else(|| args.get("url"))
            .and_then(|v| v.as_str())
            .map(|s| format!("buka {}", s.trim().chars().take(34).collect::<String>()))
            .unwrap_or_default(),
        "click_target" => args
            .get("target")
            .and_then(|v| v.as_str())
            .map(|s| format!("klik {}", s.trim().chars().take(34).collect::<String>()))
            .unwrap_or_else(|| "klik target".to_string()),
        "draw_guide" => args
            .get("target")
            .or_else(|| args.get("label"))
            .and_then(|v| v.as_str())
            .map(|s| format!("panduan {}", s.trim().chars().take(32).collect::<String>()))
            .unwrap_or_else(|| "panduan layar".to_string()),
        _ => String::new(),
    };
    if detail.is_empty() {
        format!("Menjalankan {name}...")
    } else {
        format!("Menjalankan: {detail}...")
    }
}

pub struct RealtimeLiveController {
    active: Arc<AtomicBool>,
    stop_flag: Mutex<Arc<AtomicBool>>,
    session_gen: Arc<AtomicU64>,
    playback_ring: Arc<Mutex<VecDeque<f32>>>,
    is_playing_audio: Arc<AtomicBool>,
    last_audio_ms: Arc<AtomicU64>,
    active_mic: Arc<Mutex<Option<MicCapture>>>,
    active_tcp: Arc<Mutex<Option<TcpStream>>>,
}

impl Default for RealtimeLiveController {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeLiveController {
    pub fn new() -> Self {
        Self {
            active: Arc::new(AtomicBool::new(false)),
            stop_flag: Mutex::new(Arc::new(AtomicBool::new(false))),
            session_gen: Arc::new(AtomicU64::new(0)),
            playback_ring: Arc::new(Mutex::new(VecDeque::new())),
            is_playing_audio: Arc::new(AtomicBool::new(false)),
            last_audio_ms: Arc::new(AtomicU64::new(0)),
            active_mic: Arc::new(Mutex::new(None)),
            active_tcp: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    /// Returns the cancellation flag of the currently active Realtime Live session so
    /// delegated router/executor tasks abort immediately when the user stops Live Voice.
    pub fn current_stop_flag(&self) -> Arc<AtomicBool> {
        self.stop_flag
            .lock()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(AtomicBool::new(true)))
    }

    /// Empties the 24kHz PCM playback ring immediately for barge-in interruption.
    pub fn clear_playback(&self) {
        if let Ok(mut guard) = self.playback_ring.lock() {
            guard.clear();
        }
        self.is_playing_audio.store(false, Ordering::Relaxed);
    }

    /// Stops any active Live Voice session, silences playback (<20ms), drops mic stream,
    /// shuts down the live WebSocket TCP handle immediately, and cancels delegated tasks.
    pub fn stop(&self) {
        self.session_gen.fetch_add(1, Ordering::SeqCst);
        if let Ok(guard) = self.stop_flag.lock() {
            guard.store(true, Ordering::SeqCst);
        }
        self.active.store(false, Ordering::SeqCst);
        self.clear_playback();

        if let Some(tcp) = self.active_tcp.lock().ok().and_then(|mut g| g.take()) {
            let _ = tcp.shutdown(Shutdown::Both);
        }

        let mic = self.active_mic.lock().ok().and_then(|mut g| g.take());
        if let Some(cap) = mic {
            cap.stop();
            std::thread::spawn(move || drop(cap));
        }
    }

    /// Starts a full-duplex Live Voice WebSocket session using Gemini Live or OpenAI Realtime.
    pub fn start(&self, svc: BackendServices, tool_handler: ToolDispatchFn) -> Result<(), String> {
        let settings = svc.store.get_settings();
        let is_openai = settings.realtime_provider.trim().eq_ignore_ascii_case("openai");
        let provider = if is_openai { "openai" } else { "gemini" };

        let api_key = if is_openai {
            svc.store.read_openai_api_key(Some(&svc.ui))
        } else {
            svc.store.read_gemini_api_key(Some(&svc.ui))
        };
        if api_key.trim().is_empty() {
            return Err("API key Gemini/OpenAI belum diatur di Settings -> Asisten.".to_string());
        }

        self.stop();

        let my_gen = self.session_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let my_stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut guard) = self.stop_flag.lock() {
            *guard = Arc::clone(&my_stop);
        }
        self.active.store(true, Ordering::SeqCst);
        self.clear_playback();

        // Keep hotkey manager synchronized so pressing the Live Voice hotkey again toggles OFF cleanly.
        svc.voice.hotkeys.set_live(true);
        svc.voice.hotkeys.set_busy(true);
        emit_state(&svc.ui, true, provider, "Menghubungkan...", "");
        svc.ui.send(UiEvent::VoiceLiveActive(true));

        let hybrid_router = settings.realtime_use_router_executor;
        // In Hybrid mode, SelaBar's Router + Dexter-1 captures crisp on-demand screenshots;
        // skipping continuous Gemini Live screen frames saves ~90% of AI Studio quota.
        let send_screen = settings.realtime_send_screen && !hybrid_router;
        let barge_in_enabled = settings.realtime_barge_in;
        let private_window_mode = settings.ai_private_window_mode;
        let dive_mode = settings.dive_mode;
        let model = {
            let m = settings.realtime_model.trim();
            if is_openai {
                if m.is_empty() || m.to_ascii_lowercase().starts_with("gemini") {
                    DEFAULT_OPENAI_REALTIME_MODEL.to_string()
                } else {
                    m.to_string()
                }
            } else {
                normalize_gemini_live_model(m)
            }
        };
        let voice_name = {
            let v = settings.realtime_voice_name.trim();
            if v.is_empty() {
                if is_openai {
                    DEFAULT_OPENAI_VOICE_NAME.to_string()
                } else {
                    DEFAULT_GEMINI_VOICE_NAME.to_string()
                }
            } else {
                v.to_string()
            }
        };
        let system_prompt = build_live_system_prompt(&svc.store);

        let active_flag = Arc::clone(&self.active);
        let session_gen_ref = Arc::clone(&self.session_gen);
        let playback_ring = Arc::clone(&self.playback_ring);
        let is_playing_audio = Arc::clone(&self.is_playing_audio);
        let last_audio_ms = Arc::clone(&self.last_audio_ms);
        let active_mic = Arc::clone(&self.active_mic);
        let active_tcp = Arc::clone(&self.active_tcp);
        let voice_on_err = Arc::clone(&svc.voice);

        std::thread::Builder::new()
            .name("selabar-realtime-live".to_string())
            .spawn(move || {
                let mut final_status = "Sesi suara selesai.".to_string();
                let mut auto_closed = false;
                let screen_stop = Arc::new(AtomicBool::new(false));
                let mut started_screen_ring = false;

                let run_result: Result<(), String> = (|| {
                    let _out_stream = open_playback_stream(
                        Arc::clone(&playback_ring),
                        Arc::clone(&is_playing_audio),
                        Arc::clone(&last_audio_ms),
                    )?;

                    let mut ws = open_live_ws_and_setup(
                        is_openai,
                        provider,
                        &api_key,
                        &model,
                        &voice_name,
                        &system_prompt,
                        hybrid_router,
                        send_screen,
                        &active_tcp,
                        false,
                    )?;
                    if my_stop.load(Ordering::SeqCst)
                        || session_gen_ref.load(Ordering::SeqCst) != my_gen
                    {
                        return Ok(());
                    }

                    let (mic_tx, mic_rx) = bounded::<Vec<f32>>(64);
                    let ui_rms = svc.ui.clone();
                    let last_rms_ms = Arc::new(AtomicU64::new(0));
                    let mic_stop = Arc::clone(&my_stop);
                    let mic = MicCapture::start(move |chunk| {
                        if mic_stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let now_ms = now_epoch_ms();
                        let prev = last_rms_ms.load(Ordering::Relaxed);
                        if now_ms.saturating_sub(prev) >= 50 {
                            last_rms_ms.store(now_ms, Ordering::Relaxed);
                            let rms = VoiceActivityDetector::calculate_rms(chunk);
                            let lv = (rms * 18.0).clamp(0.0, 1.0);
                            ui_rms.send(UiEvent::VoiceRms([
                                (lv * 0.55).clamp(0.05, 1.0),
                                (lv * 0.90).clamp(0.05, 1.0),
                                (lv * 1.00).clamp(0.05, 1.0),
                                (lv * 0.82).clamp(0.05, 1.0),
                                (lv * 0.48).clamp(0.05, 1.0),
                            ]));
                        }
                        let _ = mic_tx.try_send(chunk.to_vec());
                    })?;
                    if let Ok(mut guard) = active_mic.lock() {
                        *guard = Some(mic);
                    }
                    if my_stop.load(Ordering::SeqCst)
                        || session_gen_ref.load(Ordering::SeqCst) != my_gen
                    {
                        return Ok(());
                    }

                    let (screen_tx, screen_rx) = bounded::<Vec<u8>>(2);
                    if send_screen {
                        svc.screen_ring.start_session(private_window_mode);
                        started_screen_ring = true;
                        spawn_screen_watcher(&svc, screen_tx, Arc::clone(&screen_stop));
                    }

                    let (tool_res_tx, tool_res_rx) = bounded::<(u64, String, String, String)>(16);
                    // High-threshold local barge-in gate so laptop speaker output NEVER loops back
                    // into Gemini Live's server-side VAD to cause spurious self-interruptions.
                    let mut barge_in = BargeInMonitor::new(0.145, 260);
                    let mut transcript = String::new();
                    let mut turn_transcript = String::new();
                    let mut turn_audio_bytes: usize = 0;
                    let mut auto_close = AutoCloseState::default();
                    let mut current_status = "Tersambung — mendengarkan...".to_string();
                    let mut active_tool_calls: usize = 0;
                    let mut in_flight_tool_ids: HashSet<String> = HashSet::new();
                    let mut cancelled_tool_ids: HashSet<String> = HashSet::new();
                    let mut turn_complete_pending = false;
                    let mut playback_started_ms: u64 = 0;
                    let mut ws_epoch: u64 = 1;
                    let mut last_ws_ping = Instant::now();
                    let mut last_healthy_io = Instant::now();
                    let mut ws_needs_reconnect = false;
                    let mut reconnect_streak: u32 = 0;
                    let mut pending_reconnect_summary: Option<String> = None;
                    let mut last_tool_res_sent: Option<(Instant, String)> = None;
                    emit_state(&svc.ui, true, provider, &current_status, "");

                    let try_reconnect =
                        |ws_slot: &mut WebSocket<TlsStream<TcpStream>>,
                         ws_epoch_slot: &mut u64,
                         last_ping_slot: &mut Instant,
                         last_ok_slot: &mut Instant,
                         streak_slot: &mut u32,
                         pending_sum_slot: &mut Option<String>,
                         cur_status: &mut String,
                         reason: &str|
                         -> Result<(), String> {
                            if my_stop.load(Ordering::SeqCst)
                                || session_gen_ref.load(Ordering::SeqCst) != my_gen
                            {
                                return Ok(());
                            }
                            if last_ok_slot.elapsed() >= Duration::from_secs(25) {
                                *streak_slot = 0;
                            }
                            if *streak_slot >= MAX_TRANSIENT_RECONNECTS {
                                return Err(format_live_error_friendly(reason));
                            }
                            *streak_slot += 1;
                            crate::backend::logfile::append(&format!(
                                "[live] reconnecting ({}/{}) after: {}",
                                *streak_slot,
                                MAX_TRANSIENT_RECONNECTS,
                                reason.chars().take(160).collect::<String>()
                            ));
                            let _ = ws_slot.close(None);
                            if !dive_mode {
                                *cur_status = "Menyambung ulang...".to_string();
                                emit_state(&svc.ui, true, provider, cur_status, "");
                            }
                            let backoff_ms = 350 * (*streak_slot as u64);
                            std::thread::sleep(Duration::from_millis(backoff_ms));
                            if my_stop.load(Ordering::SeqCst)
                                || session_gen_ref.load(Ordering::SeqCst) != my_gen
                            {
                                return Ok(());
                            }
                            let mut fresh = open_live_ws_and_setup(
                                is_openai,
                                provider,
                                &api_key,
                                &model,
                                &voice_name,
                                &system_prompt,
                                hybrid_router,
                                send_screen,
                                &active_tcp,
                                true,
                            )?;
                            // Wait briefly for Gemini setupComplete so clientContent / audio lands cleanly.
                            if !is_openai {
                                let wait_end = Instant::now() + Duration::from_secs(3);
                                while Instant::now() < wait_end
                                    && !my_stop.load(Ordering::SeqCst)
                                    && session_gen_ref.load(Ordering::SeqCst) == my_gen
                                {
                                    match fresh.read() {
                                        Ok(Message::Text(t)) => {
                                            if parse_gemini_server_events(t.as_str())
                                                .iter()
                                                .any(|e| matches!(e, GeminiServerEvent::SetupComplete))
                                            {
                                                break;
                                            }
                                        }
                                        Ok(Message::Binary(b)) => {
                                            if let Ok(s) = std::str::from_utf8(&b) {
                                                if parse_gemini_server_events(s)
                                                    .iter()
                                                    .any(|e| matches!(e, GeminiServerEvent::SetupComplete))
                                                {
                                                    break;
                                                }
                                            }
                                        }
                                        Ok(Message::Ping(p)) => {
                                            let _ = fresh.send(Message::Pong(p));
                                        }
                                        Err(tungstenite::Error::Io(ref e))
                                            if e.kind() == ErrorKind::TimedOut
                                                || e.kind() == ErrorKind::WouldBlock =>
                                        {
                                            continue;
                                        }
                                        _ => break,
                                    }
                                }
                            }
                            *ws_slot = fresh;
                            *ws_epoch_slot = ws_epoch_slot.wrapping_add(1);
                            *last_ping_slot = Instant::now();
                            *last_ok_slot = Instant::now();
                            // Flush stale buffered mic audio accumulated during disconnect.
                            while mic_rx.try_recv().is_ok() {}
                            if let Some(summary) = pending_sum_slot.take() {
                                if let Err(se) = send_summary_after_reconnect(ws_slot, is_openai, &summary) {
                                    crate::backend::logfile::append(&format!(
                                        "[live] post-reconnect summary failed: {}",
                                        se
                                    ));
                                } else if !dive_mode {
                                    *cur_status = "Menjawab...".to_string();
                                    emit_state(&svc.ui, true, provider, cur_status, "");
                                }
                            } else if !dive_mode {
                                *cur_status = "Mendengarkan...".to_string();
                                emit_state(&svc.ui, true, provider, cur_status, "");
                            }
                            Ok(())
                        };

                    while !my_stop.load(Ordering::SeqCst)
                        && session_gen_ref.load(Ordering::SeqCst) == my_gen
                    {
                        // 0. Periodic RFC 6455 WebSocket Ping keepalive (especially critical during
                        // long 2-6 minute `run_desktop_task` executions when mic audio is paused!)
                        if !ws_needs_reconnect
                            && last_ws_ping.elapsed() >= Duration::from_secs(WS_KEEPALIVE_PING_SECS)
                        {
                            last_ws_ping = Instant::now();
                            if let Err(e) = ws.send(Message::Ping(Vec::new().into())) {
                                let err_s = format!("Ping keepalive gagal: {e}");
                                crate::backend::logfile::append(&format!("[live] {}", err_s));
                                ws_needs_reconnect = true;
                            }
                        }

                        // If a deferred reconnect was marked and no tool is running (or reconnect can happen now):
                        if ws_needs_reconnect && active_tool_calls == 0 {
                            ws_needs_reconnect = false;
                            try_reconnect(
                                &mut ws,
                                &mut ws_epoch,
                                &mut last_ws_ping,
                                &mut last_healthy_io,
                                &mut reconnect_streak,
                                &mut pending_reconnect_summary,
                                &mut current_status,
                                "Koneksi Live Voice idle timeout",
                            )?;
                        }

                        // 1. Outgoing microphone audio chunks (echo-gated during speaker playback & tool execution)
                        let mut audio_send_err: Option<String> = None;
                        while let Ok(chunk) = mic_rx.try_recv() {
                            if active_tool_calls > 0 || ws_needs_reconnect {
                                // Pause mic forwarding while SelaBar executes desktop actions so room
                                // noise or keystrokes NEVER cut off or corrupt an in-flight tool turn.
                                barge_in.reset();
                                continue;
                            }

                            let now_ms = now_epoch_ms();
                            let playing_now = !dive_mode && is_playing_audio.load(Ordering::Relaxed);
                            let in_echo_tail = !dive_mode
                                && now_ms.saturating_sub(last_audio_ms.load(Ordering::Relaxed))
                                    <= BARGE_IN_TAIL_MS;

                            if playing_now || in_echo_tail {
                                if !barge_in_enabled {
                                    barge_in.reset();
                                    continue;
                                }
                                // Ignore initial speaker onset burst before checking deliberate user barge-in.
                                if now_ms.saturating_sub(playback_started_ms)
                                    < PLAYBACK_ONSET_IGNORE_MS
                                {
                                    barge_in.reset();
                                    continue;
                                }
                                if barge_in.feed_chunk(&chunk, 16_000) {
                                    if let Ok(mut g) = playback_ring.lock() {
                                        g.clear();
                                    }
                                    is_playing_audio.store(false, Ordering::Relaxed);
                                    last_audio_ms.store(0, Ordering::Relaxed);
                                    turn_complete_pending = false;
                                    barge_in.reset();
                                    auto_close.on_user_spoke();
                                    turn_audio_bytes = 0;
                                    turn_transcript.clear();
                                    transcript.clear();
                                    current_status = "Mendengarkan...".to_string();
                                    emit_state(&svc.ui, true, provider, &current_status, "");
                                    // Fall through and forward this user speech chunk to interrupt server cleanly.
                                } else {
                                    // Suppress laptop speaker echo so Gemini's server VAD does NOT self-interrupt!
                                    continue;
                                }
                            } else {
                                barge_in.reset();
                            }

                            let payload = if is_openai {
                                let resampled = resample_linear(&chunk, 16_000, PLAYBACK_SRC_RATE);
                                let pcm = f32_to_pcm16_le(&resampled);
                                build_openai_audio_append_json(&pcm)
                            } else {
                                let pcm = f32_to_pcm16_le(&chunk);
                                build_gemini_audio_chunk_json(&pcm)
                            };
                            if let Err(e) = ws.send(Message::Text(payload.to_string().into())) {
                                audio_send_err = Some(format!("Gagal mengirim audio: {e}"));
                                break;
                            }
                            last_healthy_io = Instant::now();
                        }
                        if let Some(err_msg) = audio_send_err {
                            if is_transient_live_ws_error(&err_msg) {
                                // If a toolResult was just written into a half-open TCP buffer seconds
                                // before Windows reported WSAETIMEDOUT (10060), replay its summary!
                                if let Some((sent_at, sum)) = last_tool_res_sent.take() {
                                    if sent_at.elapsed()
                                        <= Duration::from_secs(RECONNECT_TOOL_SUMMARY_WINDOW_SECS)
                                        && pending_reconnect_summary.is_none()
                                    {
                                        pending_reconnect_summary = Some(sum);
                                    }
                                }
                                try_reconnect(
                                    &mut ws,
                                    &mut ws_epoch,
                                    &mut last_ws_ping,
                                    &mut last_healthy_io,
                                    &mut reconnect_streak,
                                    &mut pending_reconnect_summary,
                                    &mut current_status,
                                    &err_msg,
                                )?;
                                continue;
                            }
                            return Err(format_live_error_friendly(&err_msg));
                        }

                        // 1b. Once buffered 24kHz audio finishes draining after TurnComplete,
                        // cleanly flip UI back to "Mendengarkan..."
                        if turn_complete_pending
                            && active_tool_calls == 0
                            && (dive_mode || !is_playing_audio.load(Ordering::Relaxed))
                        {
                            turn_complete_pending = false;
                            if !auto_close.is_pending() {
                                current_status = "Mendengarkan...".to_string();
                                emit_state(
                                    &svc.ui,
                                    true,
                                    provider,
                                    &current_status,
                                    if dive_mode { "" } else { &transcript },
                                );
                            }
                        }

                        // 1c. Check pure auto-close state machine (waits for active tasks, turn completion, audio drain, or Dive text hold).
                        if auto_close.is_pending() {
                            let queue_len = playback_ring.lock().map(|g| g.len()).unwrap_or(0);
                            let check = AutoCloseCheck {
                                now_ms: now_epoch_ms(),
                                active_desktop_tasks: active_tool_calls,
                                is_playing_audio: is_playing_audio.load(Ordering::Relaxed),
                                playback_queue_len: queue_len,
                                last_audio_ms: last_audio_ms.load(Ordering::Relaxed),
                                dive_mode,
                                has_farewell_text: !transcript.trim().is_empty()
                                    || !turn_transcript.trim().is_empty(),
                            };
                            if auto_close.evaluate(check) == AutoCloseAction::CloseNow {
                                crate::backend::logfile::append("[live] auto_close_after_goodbye");
                                auto_closed = true;
                                break;
                            }
                        }

                        // 2. Outgoing changed screen frames (Native Gemini Live only)
                        if send_screen && !is_openai && active_tool_calls == 0 && !ws_needs_reconnect {
                            while let Ok(jpeg) = screen_rx.try_recv() {
                                let payload = build_gemini_image_chunk_json(&jpeg);
                                if ws.send(Message::Text(payload.to_string().into())).is_err() {
                                    ws_needs_reconnect = true;
                                    break;
                                }
                            }
                        } else {
                            while screen_rx.try_recv().is_ok() {}
                        }

                        // 3. Completed tool responses
                        while let Ok((res_epoch, call_id, name, output)) = tool_res_rx.try_recv() {
                            if !call_id.is_empty() {
                                in_flight_tool_ids.remove(&call_id);
                                if cancelled_tool_ids.remove(&call_id) {
                                    crate::backend::logfile::append(&format!(
                                        "[live] dropped stale tool_res for cancelled id={} name={}",
                                        call_id, name
                                    ));
                                    continue;
                                }
                            }
                            active_tool_calls = active_tool_calls.saturating_sub(1);

                            if ws_needs_reconnect || res_epoch != ws_epoch {
                                // Socket dropped or rotated while the long tool was running ->
                                // reconnect cleanly and deliver the task result via clientContent!
                                ws_needs_reconnect = false;
                                pending_reconnect_summary = Some(output.clone());
                                if res_epoch != ws_epoch {
                                    if let Err(se) =
                                        send_summary_after_reconnect(&mut ws, is_openai, &output)
                                    {
                                        if is_transient_live_ws_error(&se) {
                                            try_reconnect(
                                                &mut ws,
                                                &mut ws_epoch,
                                                &mut last_ws_ping,
                                                &mut last_healthy_io,
                                                &mut reconnect_streak,
                                                &mut pending_reconnect_summary,
                                                &mut current_status,
                                                &se,
                                            )?;
                                        } else {
                                            return Err(format_live_error_friendly(&se));
                                        }
                                    } else {
                                        pending_reconnect_summary = None;
                                    }
                                } else {
                                    try_reconnect(
                                        &mut ws,
                                        &mut ws_epoch,
                                        &mut last_ws_ping,
                                        &mut last_healthy_io,
                                        &mut reconnect_streak,
                                        &mut pending_reconnect_summary,
                                        &mut current_status,
                                        "Koneksi Live Voice timeout saat menjalankan tugas",
                                    )?;
                                }
                                if active_tool_calls == 0 {
                                    auto_close.on_all_tasks_delivered(now_epoch_ms());
                                }
                                continue;
                            }

                            // In non-hybrid mode, push a fresh post-action screen frame BEFORE
                            // toolResponse so Gemini Live sees the exact updated UI immediately!
                            if send_screen && !is_openai && is_visual_live_tool(&name) {
                                let frame = svc
                                    .screen_ring
                                    .take_pending_closeup()
                                    .or_else(|| svc.screen_ring.capture_now_if_stale(120));
                                if let Some(frame) = frame {
                                    if !frame.jpeg_bytes.is_empty() {
                                        let img_msg =
                                            build_gemini_image_chunk_json(&frame.jpeg_bytes);
                                        let _ = ws.send(Message::Text(img_msg.to_string().into()));
                                    }
                                }
                            }

                            let send_res: Result<(), String> = if is_openai {
                                let out_msg = build_openai_tool_output_json(&call_id, &output);
                                ws.send(Message::Text(out_msg.to_string().into()))
                                    .map_err(|e| format!("Gagal mengirim hasil tool: {e}"))
                                    .and_then(|_| {
                                        ws.send(Message::Text(
                                            json!({ "type": "response.create" }).to_string().into(),
                                        ))
                                        .map_err(|e| format!("Gagal memicu respons OpenAI: {e}"))
                                    })
                            } else {
                                let out_msg =
                                    build_gemini_tool_response_json(&call_id, &name, &output);
                                ws.send(Message::Text(out_msg.to_string().into()))
                                    .map_err(|e| format!("Gagal mengirim hasil tool Gemini: {e}"))
                            };

                            if let Err(err_msg) = send_res {
                                if is_transient_live_ws_error(&err_msg) {
                                    pending_reconnect_summary = Some(output);
                                    try_reconnect(
                                        &mut ws,
                                        &mut ws_epoch,
                                        &mut last_ws_ping,
                                        &mut last_healthy_io,
                                        &mut reconnect_streak,
                                        &mut pending_reconnect_summary,
                                        &mut current_status,
                                        &err_msg,
                                    )?;
                                    continue;
                                }
                                return Err(format_live_error_friendly(&err_msg));
                            }
                            last_healthy_io = Instant::now();
                            last_tool_res_sent = Some((Instant::now(), output));
                            if active_tool_calls == 0 {
                                auto_close.on_all_tasks_delivered(now_epoch_ms());
                            }
                            if active_tool_calls == 0 && !dive_mode {
                                current_status = "Menjawab...".to_string();
                                emit_state(&svc.ui, true, provider, &current_status, &transcript);
                            }
                        }

                        // 4. Incoming WebSocket messages (Gemini Live v1beta often sends JSON inside Binary frames)
                        match ws.read() {
                            Ok(Message::Text(txt)) if is_openai => {
                                let raw = txt.as_str();
                                match parse_openai_server_event(raw) {
                                    OpenAiServerEvent::AudioDelta24k(pcm) => {
                                        let now_ms = now_epoch_ms();
                                        if auto_close.on_model_audio(now_ms) {
                                            turn_audio_bytes =
                                                turn_audio_bytes.saturating_add(pcm.len());
                                            if !dive_mode {
                                                if !is_playing_audio.load(Ordering::Relaxed) {
                                                    playback_started_ms = now_ms;
                                                }
                                                push_playback_pcm24k(
                                                    &playback_ring,
                                                    &is_playing_audio,
                                                    &last_audio_ms,
                                                    &pcm,
                                                );
                                                turn_complete_pending = false;
                                            }
                                            if !dive_mode && current_status != "Berbicara..." {
                                                current_status = "Berbicara...".to_string();
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    &transcript,
                                                );
                                            }
                                        }
                                    }
                                    OpenAiServerEvent::TranscriptDelta(delta) => {
                                        if auto_close.on_model_transcript(now_epoch_ms()) {
                                            append_transcript_capped(&mut turn_transcript, &delta);
                                            append_transcript_capped(&mut transcript, &delta);
                                            if dive_mode {
                                                svc.guide_overlay
                                                    .ensure_window_started(svc.ui.clone());
                                                let clip = clip_dive_pill_text(&transcript, 110);
                                                svc.guide_overlay
                                                    .set_pointer_done_here(&clip, true);
                                            } else {
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    &transcript,
                                                );
                                            }
                                        }
                                    }
                                    OpenAiServerEvent::SpeechStarted => {
                                        auto_close.on_user_spoke();
                                        if active_tool_calls == 0 {
                                            if let Ok(mut g) = playback_ring.lock() {
                                                g.clear();
                                            }
                                            is_playing_audio.store(false, Ordering::Relaxed);
                                            turn_complete_pending = false;
                                            barge_in.reset();
                                            turn_audio_bytes = 0;
                                            turn_transcript.clear();
                                            transcript.clear();
                                            current_status = "Mendengarkan...".to_string();
                                            emit_state(
                                                &svc.ui,
                                                true,
                                                provider,
                                                &current_status,
                                                "",
                                            );
                                        }
                                    }
                                    OpenAiServerEvent::FunctionCall {
                                        call_id,
                                        name,
                                        args,
                                    } => {
                                        if is_end_conversation_tool(&name) {
                                            let already_spoke = already_spoke_farewell_in_turn(
                                                &turn_transcript,
                                                turn_audio_bytes,
                                                dive_mode,
                                            );
                                            let dec = auto_close.on_end_conversation_call(
                                                now_epoch_ms(),
                                                active_tool_calls,
                                                false,
                                                already_spoke,
                                                turn_audio_bytes > 0,
                                            );
                                            crate::backend::logfile::append(&format!(
                                                "[live][end_conversation] provider=openai decision={dec:?}"
                                            ));
                                            let out_msg = build_openai_tool_output_json(
                                                &call_id,
                                                end_conversation_tool_response(dec),
                                            );
                                            let _ = ws.send(Message::Text(
                                                out_msg.to_string().into(),
                                            ));
                                            if dec != EndCallDecision::AlreadySpokeFarewell {
                                                let _ = ws.send(Message::Text(
                                                    json!({ "type": "response.create" })
                                                        .to_string()
                                                        .into(),
                                                ));
                                            }
                                            continue;
                                        }
                                        auto_close.on_desktop_task_started();
                                        turn_audio_bytes = 0;
                                        turn_transcript.clear();
                                        active_tool_calls += 1;
                                        turn_complete_pending = false;
                                        current_status = format_live_tool_status(&name, &args);
                                        if dive_mode {
                                            svc.guide_overlay
                                                .ensure_window_started(svc.ui.clone());
                                            svc.guide_overlay
                                                .set_pointer_thinking_here(current_status.clone());
                                        } else {
                                            emit_state(
                                                &svc.ui,
                                                true,
                                                provider,
                                                &current_status,
                                                &transcript,
                                            );
                                        }
                                        let handler = Arc::clone(&tool_handler);
                                        let res_tx = tool_res_tx.clone();
                                        let call_epoch = ws_epoch;
                                        svc.rt.spawn(async move {
                                            let out = (handler)(name.clone(), args).await;
                                            let _ = res_tx.send((call_epoch, call_id, name, out));
                                        });
                                    }
                                    OpenAiServerEvent::ResponseDone => {
                                        auto_close.on_turn_complete(now_epoch_ms());
                                        if !auto_close.is_pending() {
                                            turn_audio_bytes = 0;
                                            turn_transcript.clear();
                                        }
                                        if dive_mode && !transcript.trim().is_empty() {
                                            let clip = clip_dive_pill_text(&transcript, 110);
                                            svc.guide_overlay.set_pointer_done_here(&clip, true);
                                        }
                                        if !dive_mode && is_playing_audio.load(Ordering::Relaxed) {
                                            turn_complete_pending = true;
                                        } else if active_tool_calls == 0 && !auto_close.is_pending()
                                        {
                                            current_status = "Mendengarkan...".to_string();
                                            emit_state(
                                                &svc.ui,
                                                true,
                                                provider,
                                                &current_status,
                                                if dive_mode { "" } else { &transcript },
                                            );
                                        }
                                    }
                                    OpenAiServerEvent::Error(msg) => {
                                        return Err(format!("OpenAI Realtime error: {msg}"));
                                    }
                                    OpenAiServerEvent::Other => {}
                                }
                            }
                            Ok(Message::Text(txt)) => {
                                let raw = txt.as_str();
                                for ev in parse_gemini_server_events(raw) {
                                    match ev {
                                        GeminiServerEvent::SetupComplete => {
                                            crate::backend::logfile::append(
                                                "[live] setup_complete (text)",
                                            );
                                            current_status = "Mendengarkan...".to_string();
                                            emit_state(
                                                &svc.ui,
                                                true,
                                                provider,
                                                &current_status,
                                                "",
                                            );
                                        }
                                        GeminiServerEvent::AudioPcm24k(pcm) => {
                                            let now_ms = now_epoch_ms();
                                            if auto_close.on_model_audio(now_ms) {
                                                turn_audio_bytes =
                                                    turn_audio_bytes.saturating_add(pcm.len());
                                                if !dive_mode {
                                                    if !is_playing_audio.load(Ordering::Relaxed) {
                                                        playback_started_ms = now_ms;
                                                    }
                                                    push_playback_pcm24k(
                                                        &playback_ring,
                                                        &is_playing_audio,
                                                        &last_audio_ms,
                                                        &pcm,
                                                    );
                                                    turn_complete_pending = false;
                                                }
                                                if !dive_mode && current_status != "Berbicara..." {
                                                    current_status = "Berbicara...".to_string();
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        &transcript,
                                                    );
                                                }
                                            }
                                        }
                                        GeminiServerEvent::Transcript(delta) => {
                                            if auto_close.on_model_transcript(now_epoch_ms()) {
                                                append_transcript_capped(
                                                    &mut turn_transcript,
                                                    &delta,
                                                );
                                                append_transcript_capped(&mut transcript, &delta);
                                                if dive_mode {
                                                    svc.guide_overlay
                                                        .ensure_window_started(svc.ui.clone());
                                                    let clip =
                                                        clip_dive_pill_text(&transcript, 110);
                                                    svc.guide_overlay
                                                        .set_pointer_done_here(&clip, true);
                                                } else {
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        &transcript,
                                                    );
                                                }
                                            }
                                        }
                                        GeminiServerEvent::Interrupted => {
                                            auto_close.on_user_spoke();
                                            if active_tool_calls == 0 {
                                                if let Ok(mut g) = playback_ring.lock() {
                                                    g.clear();
                                                }
                                                is_playing_audio.store(false, Ordering::Relaxed);
                                                turn_complete_pending = false;
                                                barge_in.reset();
                                                turn_audio_bytes = 0;
                                                turn_transcript.clear();
                                                transcript.clear();
                                                current_status = "Mendengarkan...".to_string();
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    "",
                                                );
                                            }
                                        }
                                        GeminiServerEvent::TurnComplete => {
                                            auto_close.on_turn_complete(now_epoch_ms());
                                            if !auto_close.is_pending() {
                                                turn_audio_bytes = 0;
                                                turn_transcript.clear();
                                            }
                                            if dive_mode && !transcript.trim().is_empty() {
                                                let clip = clip_dive_pill_text(&transcript, 110);
                                                svc.guide_overlay
                                                    .set_pointer_done_here(&clip, true);
                                            }
                                            if !dive_mode
                                                && is_playing_audio.load(Ordering::Relaxed)
                                            {
                                                turn_complete_pending = true;
                                            } else if active_tool_calls == 0
                                                && !auto_close.is_pending()
                                            {
                                                current_status = "Mendengarkan...".to_string();
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    if dive_mode { "" } else { &transcript },
                                                );
                                            }
                                        }
                                        GeminiServerEvent::ToolCalls(calls) => {
                                            let has_action_in_batch = calls
                                                .iter()
                                                .any(|(_, n, _)| !is_end_conversation_tool(n));
                                            for (call_id, name, args) in calls {
                                                if is_end_conversation_tool(&name) {
                                                    let already_spoke =
                                                        already_spoke_farewell_in_turn(
                                                            &turn_transcript,
                                                            turn_audio_bytes,
                                                            dive_mode,
                                                        );
                                                    let dec = auto_close.on_end_conversation_call(
                                                        now_epoch_ms(),
                                                        active_tool_calls,
                                                        has_action_in_batch,
                                                        already_spoke,
                                                        turn_audio_bytes > 0,
                                                    );
                                                    crate::backend::logfile::append(&format!(
                                                        "[live][end_conversation] provider=gemini decision={dec:?}"
                                                    ));
                                                    let out_msg = build_gemini_tool_response_json(
                                                        &call_id,
                                                        &name,
                                                        end_conversation_tool_response(dec),
                                                    );
                                                    let _ = ws.send(Message::Text(
                                                        out_msg.to_string().into(),
                                                    ));
                                                    continue;
                                                }
                                                auto_close.on_desktop_task_started();
                                                turn_audio_bytes = 0;
                                                turn_transcript.clear();
                                                active_tool_calls += 1;
                                                if !call_id.is_empty() {
                                                    cancelled_tool_ids.remove(&call_id);
                                                    in_flight_tool_ids.insert(call_id.clone());
                                                }
                                                turn_complete_pending = false;
                                                transcript.clear();
                                                current_status =
                                                    format_live_tool_status(&name, &args);
                                                if dive_mode {
                                                    svc.guide_overlay
                                                        .ensure_window_started(svc.ui.clone());
                                                    svc.guide_overlay.set_pointer_thinking_here(
                                                        current_status.clone(),
                                                    );
                                                } else {
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        "",
                                                    );
                                                }
                                                let handler = Arc::clone(&tool_handler);
                                                let res_tx = tool_res_tx.clone();
                                                let call_epoch = ws_epoch;
                                                svc.rt.spawn(async move {
                                                    let out =
                                                        (handler)(name.clone(), args).await;
                                                    let _ = res_tx
                                                        .send((call_epoch, call_id, name, out));
                                                });
                                            }
                                        }
                                        GeminiServerEvent::ToolCallCancellation(ids) => {
                                            crate::backend::logfile::append(&format!(
                                                "[live] tool_cancelled ids={}",
                                                ids.join(",")
                                            ));
                                            for cid in ids {
                                                if in_flight_tool_ids.remove(&cid) {
                                                    active_tool_calls =
                                                        active_tool_calls.saturating_sub(1);
                                                }
                                                cancelled_tool_ids.insert(cid);
                                            }
                                            if active_tool_calls == 0 && !dive_mode {
                                                current_status = "Mendengarkan...".to_string();
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    "",
                                                );
                                            }
                                        }
                                        GeminiServerEvent::Other => {}
                                    }
                                }
                            }
                            Ok(Message::Binary(bin)) if !is_openai => {
                                if let Ok(raw) = std::str::from_utf8(&bin) {
                                    for ev in parse_gemini_server_events(raw) {
                                        match ev {
                                            GeminiServerEvent::SetupComplete => {
                                                crate::backend::logfile::append(
                                                    "[live] setup_complete (binary)",
                                                );
                                                current_status = "Mendengarkan...".to_string();
                                                emit_state(
                                                    &svc.ui,
                                                    true,
                                                    provider,
                                                    &current_status,
                                                    "",
                                                );
                                            }
                                            GeminiServerEvent::AudioPcm24k(pcm) => {
                                                let now_ms = now_epoch_ms();
                                                if auto_close.on_model_audio(now_ms) {
                                                    turn_audio_bytes =
                                                        turn_audio_bytes.saturating_add(pcm.len());
                                                    if !dive_mode {
                                                        if !is_playing_audio.load(Ordering::Relaxed)
                                                        {
                                                            playback_started_ms = now_ms;
                                                        }
                                                        push_playback_pcm24k(
                                                            &playback_ring,
                                                            &is_playing_audio,
                                                            &last_audio_ms,
                                                            &pcm,
                                                        );
                                                        turn_complete_pending = false;
                                                    }
                                                    if !dive_mode
                                                        && current_status != "Berbicara..."
                                                    {
                                                        current_status =
                                                            "Berbicara...".to_string();
                                                        emit_state(
                                                            &svc.ui,
                                                            true,
                                                            provider,
                                                            &current_status,
                                                            &transcript,
                                                        );
                                                    }
                                                }
                                            }
                                            GeminiServerEvent::Transcript(delta) => {
                                                if auto_close.on_model_transcript(now_epoch_ms()) {
                                                    append_transcript_capped(
                                                        &mut turn_transcript,
                                                        &delta,
                                                    );
                                                    append_transcript_capped(
                                                        &mut transcript,
                                                        &delta,
                                                    );
                                                    if dive_mode {
                                                        svc.guide_overlay
                                                            .ensure_window_started(svc.ui.clone());
                                                        let clip =
                                                            clip_dive_pill_text(&transcript, 110);
                                                        svc.guide_overlay
                                                            .set_pointer_done_here(&clip, true);
                                                    } else {
                                                        emit_state(
                                                            &svc.ui,
                                                            true,
                                                            provider,
                                                            &current_status,
                                                            &transcript,
                                                        );
                                                    }
                                                }
                                            }
                                            GeminiServerEvent::Interrupted => {
                                                auto_close.on_user_spoke();
                                                if active_tool_calls == 0 {
                                                    if let Ok(mut g) = playback_ring.lock() {
                                                        g.clear();
                                                    }
                                                    is_playing_audio
                                                        .store(false, Ordering::Relaxed);
                                                    turn_complete_pending = false;
                                                    barge_in.reset();
                                                    turn_audio_bytes = 0;
                                                    turn_transcript.clear();
                                                    transcript.clear();
                                                    current_status = "Mendengarkan...".to_string();
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        "",
                                                    );
                                                }
                                            }
                                            GeminiServerEvent::TurnComplete => {
                                                auto_close.on_turn_complete(now_epoch_ms());
                                                if !auto_close.is_pending() {
                                                    turn_audio_bytes = 0;
                                                    turn_transcript.clear();
                                                }
                                                if dive_mode && !transcript.trim().is_empty() {
                                                    let clip =
                                                        clip_dive_pill_text(&transcript, 110);
                                                    svc.guide_overlay
                                                        .set_pointer_done_here(&clip, true);
                                                }
                                                if !dive_mode
                                                    && is_playing_audio.load(Ordering::Relaxed)
                                                {
                                                    turn_complete_pending = true;
                                                } else if active_tool_calls == 0
                                                    && !auto_close.is_pending()
                                                {
                                                    current_status = "Mendengarkan...".to_string();
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        if dive_mode { "" } else { &transcript },
                                                    );
                                                }
                                            }
                                            GeminiServerEvent::ToolCalls(calls) => {
                                                let has_action_in_batch = calls
                                                    .iter()
                                                    .any(|(_, n, _)| !is_end_conversation_tool(n));
                                                for (call_id, name, args) in calls {
                                                    if is_end_conversation_tool(&name) {
                                                        let already_spoke =
                                                            already_spoke_farewell_in_turn(
                                                                &turn_transcript,
                                                                turn_audio_bytes,
                                                                dive_mode,
                                                            );
                                                        let dec = auto_close
                                                            .on_end_conversation_call(
                                                                now_epoch_ms(),
                                                                active_tool_calls,
                                                                has_action_in_batch,
                                                                already_spoke,
                                                                turn_audio_bytes > 0,
                                                            );
                                                        crate::backend::logfile::append(&format!(
                                                            "[live][end_conversation] provider=gemini decision={dec:?}"
                                                        ));
                                                        let out_msg =
                                                            build_gemini_tool_response_json(
                                                                &call_id,
                                                                &name,
                                                                end_conversation_tool_response(dec),
                                                            );
                                                        let _ = ws.send(Message::Text(
                                                            out_msg.to_string().into(),
                                                        ));
                                                        continue;
                                                    }
                                                    auto_close.on_desktop_task_started();
                                                    turn_audio_bytes = 0;
                                                    turn_transcript.clear();
                                                    active_tool_calls += 1;
                                                    if !call_id.is_empty() {
                                                        cancelled_tool_ids.remove(&call_id);
                                                        in_flight_tool_ids.insert(call_id.clone());
                                                    }
                                                    turn_complete_pending = false;
                                                    transcript.clear();
                                                    current_status =
                                                        format_live_tool_status(&name, &args);
                                                    if dive_mode {
                                                        svc.guide_overlay
                                                            .ensure_window_started(svc.ui.clone());
                                                        svc.guide_overlay.set_pointer_thinking_here(
                                                            current_status.clone(),
                                                        );
                                                    } else {
                                                        emit_state(
                                                            &svc.ui,
                                                            true,
                                                            provider,
                                                            &current_status,
                                                            "",
                                                        );
                                                    }
                                                    let handler = Arc::clone(&tool_handler);
                                                    let res_tx = tool_res_tx.clone();
                                                    let call_epoch = ws_epoch;
                                                    svc.rt.spawn(async move {
                                                        let out =
                                                            (handler)(name.clone(), args).await;
                                                        let _ = res_tx
                                                            .send((call_epoch, call_id, name, out));
                                                    });
                                                }
                                            }
                                            GeminiServerEvent::ToolCallCancellation(ids) => {
                                                crate::backend::logfile::append(&format!(
                                                    "[live] tool_cancelled ids={}",
                                                    ids.join(",")
                                                ));
                                                for cid in ids {
                                                    if in_flight_tool_ids.remove(&cid) {
                                                        active_tool_calls =
                                                            active_tool_calls.saturating_sub(1);
                                                    }
                                                    cancelled_tool_ids.insert(cid);
                                                }
                                                if active_tool_calls == 0 && !dive_mode {
                                                    current_status = "Mendengarkan...".to_string();
                                                    emit_state(
                                                        &svc.ui,
                                                        true,
                                                        provider,
                                                        &current_status,
                                                        "",
                                                    );
                                                }
                                            }
                                            GeminiServerEvent::Other => {}
                                        }
                                    }
                                }
                            }
                            Ok(Message::Ping(p)) => {
                                last_healthy_io = Instant::now();
                                let _ = ws.send(Message::Pong(p));
                            }
                            Ok(Message::Pong(_)) => {
                                last_healthy_io = Instant::now();
                            }
                            Ok(Message::Close(frame)) => {
                                let close_desc = if let Some(cf) = frame {
                                    let s = format!(
                                        "ws_close code={:?} reason=\"{}\"",
                                        cf.code, cf.reason
                                    );
                                    crate::backend::logfile::append(&format!("[live] {}", s));
                                    s
                                } else {
                                    crate::backend::logfile::append("[live] ws_close (no frame)");
                                    "ws_close".to_string()
                                };
                                if my_stop.load(Ordering::SeqCst)
                                    || session_gen_ref.load(Ordering::SeqCst) != my_gen
                                {
                                    break;
                                }
                                if active_tool_calls > 0 {
                                    ws_needs_reconnect = true;
                                    continue;
                                }
                                if try_reconnect(
                                    &mut ws,
                                    &mut ws_epoch,
                                    &mut last_ws_ping,
                                    &mut last_healthy_io,
                                    &mut reconnect_streak,
                                    &mut pending_reconnect_summary,
                                    &mut current_status,
                                    &close_desc,
                                )
                                .is_ok()
                                {
                                    continue;
                                }
                                break;
                            }
                            Ok(_) => {}
                            Err(tungstenite::Error::Io(ref e))
                                if e.kind() == ErrorKind::TimedOut
                                    || e.kind() == ErrorKind::WouldBlock =>
                            {
                                continue;
                            }
                            Err(tungstenite::Error::ConnectionClosed)
                            | Err(tungstenite::Error::AlreadyClosed) => {
                                if my_stop.load(Ordering::SeqCst)
                                    || session_gen_ref.load(Ordering::SeqCst) != my_gen
                                {
                                    break;
                                }
                                if active_tool_calls > 0 {
                                    ws_needs_reconnect = true;
                                    continue;
                                }
                                try_reconnect(
                                    &mut ws,
                                    &mut ws_epoch,
                                    &mut last_ws_ping,
                                    &mut last_healthy_io,
                                    &mut reconnect_streak,
                                    &mut pending_reconnect_summary,
                                    &mut current_status,
                                    "ConnectionClosed",
                                )?;
                                continue;
                            }
                            Err(e) => {
                                if my_stop.load(Ordering::SeqCst)
                                    || session_gen_ref.load(Ordering::SeqCst) != my_gen
                                {
                                    break;
                                }
                                let err_msg = format!("Koneksi Live Voice terputus: {e}");
                                if is_transient_live_ws_error(&err_msg) {
                                    if active_tool_calls > 0 {
                                        ws_needs_reconnect = true;
                                        continue;
                                    }
                                    try_reconnect(
                                        &mut ws,
                                        &mut ws_epoch,
                                        &mut last_ws_ping,
                                        &mut last_healthy_io,
                                        &mut reconnect_streak,
                                        &mut pending_reconnect_summary,
                                        &mut current_status,
                                        &err_msg,
                                    )?;
                                    continue;
                                }
                                return Err(format_live_error_friendly(&err_msg));
                            }
                        }
                    }

                    let _ = ws.close(None);
                    Ok(())
                })();

                if let Err(err) = run_result {
                    if !my_stop.load(Ordering::SeqCst) {
                        eprintln!("[RealtimeLive] {err}");
                        crate::backend::logfile::append(&format!("[live] error: {err}"));
                        final_status = format_live_error_friendly(&err);
                    }
                }

                screen_stop.store(true, Ordering::Relaxed);
                if started_screen_ring {
                    svc.screen_ring.stop_session();
                }

                if let Ok(mut g) = active_tcp.lock() {
                    *g = None;
                }

                if session_gen_ref.load(Ordering::SeqCst) == my_gen {
                    if auto_closed {
                        // Reuse the existing stop path so stop_flag, active, playback, TCP, and mic tear down identically.
                        svc.realtime_live.stop();
                        if dive_mode {
                            svc.guide_overlay.hide_pointer();
                        }
                    } else {
                        let mic = active_mic.lock().ok().and_then(|mut g| g.take());
                        if let Some(cap) = mic {
                            cap.stop();
                            drop(cap);
                        }
                        if let Ok(mut g) = playback_ring.lock() {
                            g.clear();
                        }
                        is_playing_audio.store(false, Ordering::Relaxed);
                        active_flag.store(false, Ordering::SeqCst);
                    }
                    svc.voice.hotkeys.set_live(false);
                    svc.voice.hotkeys.set_busy(false);
                    svc.voice.hotkeys.set_escape_captured(false);
                    svc.ui.send(UiEvent::VoiceRms([0.05; 5]));
                    emit_state(&svc.ui, false, provider, &final_status, "");
                    svc.ui.send(UiEvent::VoiceLiveActive(false));
                }
            })
            .map_err(|e| {
                self.stop();
                voice_on_err.hotkeys.set_live(false);
                voice_on_err.hotkeys.set_busy(false);
                format!("Gagal memulai thread Live Voice: {e}")
            })?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm16_roundtrip_and_clamping() {
        let input = [-1.5_f32, -1.0, -0.5, 0.0, 0.25, 0.5, 1.0, 2.0, f32::NAN];
        let bytes = f32_to_pcm16_le(&input);
        assert_eq!(bytes.len(), input.len() * 2);
        let decoded = pcm16_le_to_f32(&bytes);
        assert_eq!(decoded.len(), input.len());

        assert!(decoded[0] <= -0.99);
        assert!((decoded[1] - -1.0).abs() < 0.001);
        assert!((decoded[2] - -0.5).abs() < 0.001);
        assert!(decoded[3].abs() < 0.001);
        assert!((decoded[4] - 0.25).abs() < 0.001);
        assert!((decoded[5] - 0.5).abs() < 0.001);
        assert!((decoded[6] - 1.0).abs() < 0.002);
        assert!(decoded[7] >= 0.99);
        assert!(decoded[8].abs() < 0.001);
    }

    #[test]
    fn resample_linear_scales_16k_to_24k_and_24k_to_48k() {
        let inp_16k: Vec<f32> = (0..160).map(|i| (i as f32 / 159.0) * 2.0 - 1.0).collect();
        let out_24k = resample_linear(&inp_16k, 16_000, 24_000);
        assert_eq!(out_24k.len(), 240);
        assert!(out_24k.iter().all(|s| *s >= -1.0 && *s <= 1.0));
        assert!((out_24k[0] - inp_16k[0]).abs() < 1e-4);
        assert!((out_24k[239] - inp_16k[159]).abs() < 0.02);

        let out_48k = resample_linear(&out_24k, 24_000, 48_000);
        assert_eq!(out_48k.len(), 480);
        assert!(out_48k.iter().all(|s| *s >= -1.0 && *s <= 1.0));

        assert!(resample_linear(&[], 16_000, 24_000).is_empty());
        assert_eq!(resample_linear(&inp_16k, 16_000, 16_000), inp_16k);
    }

    #[test]
    fn gemini_live_url_includes_generative_service_and_upgrades_legacy_model() {
        let url = build_gemini_live_ws_url("AIzaTest123");
        assert_eq!(
            url,
            "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key=AIzaTest123"
        );
        assert_eq!(
            normalize_gemini_live_model("gemini-2.5-flash-native-audio-preview-09-2025"),
            DEFAULT_GEMINI_LIVE_MODEL
        );
        assert_eq!(normalize_gemini_live_model(""), DEFAULT_GEMINI_LIVE_MODEL);
        assert_eq!(
            normalize_gemini_live_model("gemini-live-2.5-flash-native-audio"),
            "gemini-live-2.5-flash-native-audio"
        );
    }

    #[test]
    fn gemini_builders_and_parser_cover_all_events() {
        let setup = build_gemini_setup_json(
            "gemini-2.5-flash-native-audio-preview-12-2025",
            "Aoede",
            "Instruksi sistem",
        );
        assert_eq!(
            setup["setup"]["model"],
            "models/gemini-2.5-flash-native-audio-preview-12-2025"
        );
        assert_eq!(setup["setup"]["generationConfig"]["responseModalities"][0], "AUDIO");
        assert_eq!(
            setup["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"],
            "Aoede"
        );
        let decls = setup["setup"]["tools"][0]["functionDeclarations"]
            .as_array()
            .unwrap();
        let names: Vec<&str> = decls.iter().filter_map(|d| d["name"].as_str()).collect();
        for required in [
            "draw_guide",
            "clear_guide",
            "act_element",
            "click_target",
            "instant_action",
            "inspect_screen",
            "delegate_task",
        ] {
            assert!(names.contains(&required), "missing Gemini tool {required}");
        }

        let audio_msg = build_gemini_audio_chunk_json(&[1, 2, 3, 4]);
        assert_eq!(
            audio_msg["realtimeInput"]["mediaChunks"][0]["mimeType"],
            "audio/pcm;rate=16000"
        );
        assert_eq!(
            audio_msg["realtimeInput"]["mediaChunks"][0]["data"],
            BASE64.encode([1, 2, 3, 4])
        );

        let img_msg = build_gemini_image_chunk_json(&[0xFF, 0xD8, 0xFF]);
        assert_eq!(
            img_msg["realtimeInput"]["mediaChunks"][0]["mimeType"],
            "image/jpeg"
        );

        let resp_msg = build_gemini_tool_response_json("call-1", "click_target", "ok");
        assert_eq!(
            resp_msg["toolResponse"]["functionResponses"][0]["id"],
            "call-1"
        );
        assert_eq!(
            resp_msg["toolResponse"]["functionResponses"][0]["name"],
            "click_target"
        );
        assert_eq!(
            resp_msg["toolResponse"]["functionResponses"][0]["response"]["output"],
            "ok"
        );

        assert_eq!(
            parse_gemini_server_message(r#"{"setupComplete":{}}"#),
            GeminiServerEvent::SetupComplete
        );
        assert_eq!(
            parse_gemini_server_message(r#"{"serverContent":{"interrupted":true}}"#),
            GeminiServerEvent::Interrupted
        );
        assert_eq!(
            parse_gemini_server_message(r#"{"serverContent":{"turnComplete":true}}"#),
            GeminiServerEvent::TurnComplete
        );

        let b64_pcm = BASE64.encode([0x10u8, 0x00, 0x20, 0x00]);
        let audio_raw = format!(
            r#"{{"serverContent":{{"modelTurn":{{"parts":[{{"inlineData":{{"mimeType":"audio/pcm;rate=24000","data":"{b64_pcm}"}}}}]}}}}}}"#
        );
        assert_eq!(
            parse_gemini_server_message(&audio_raw),
            GeminiServerEvent::AudioPcm24k(vec![0x10, 0x00, 0x20, 0x00])
        );

        let tr_raw = r#"{"serverContent":{"outputTranscription":{"text":"Halo bro"}}}"#;
        assert_eq!(
            parse_gemini_server_message(tr_raw),
            GeminiServerEvent::Transcript("Halo bro".to_string())
        );

        let thought_raw = r#"{"serverContent":{"modelTurn":{"parts":[{"thought":true,"text":"**Internal thought**"}]}}}"#;
        assert_eq!(
            parse_gemini_server_message(thought_raw),
            GeminiServerEvent::Other
        );

        let tc_raw = r#"{"toolCall":{"functionCalls":[{"id":"c42","name":"instant_action","args":{"action":"scroll_down"}}]}}"#;
        assert_eq!(
            parse_gemini_server_message(tc_raw),
            GeminiServerEvent::ToolCalls(vec![(
                "c42".to_string(),
                "instant_action".to_string(),
                json!({"action": "scroll_down"})
            )])
        );

        let cancel_raw = r#"{"toolCallCancellation":{"ids":["c42","c43"]}}"#;
        assert_eq!(
            parse_gemini_server_message(cancel_raw),
            GeminiServerEvent::ToolCallCancellation(vec!["c42".to_string(), "c43".to_string()])
        );
    }

    #[test]
    fn openai_builders_and_parser_cover_all_events() {
        let sess = build_openai_session_update_json("alloy", "System");
        assert_eq!(sess["type"], "session.update");
        assert_eq!(sess["session"]["voice"], "alloy");
        assert_eq!(sess["session"]["input_audio_format"], "pcm16");
        assert_eq!(sess["session"]["output_audio_format"], "pcm16");
        assert_eq!(sess["session"]["turn_detection"]["type"], "server_vad");
        assert_eq!(sess["session"]["modalities"], json!(["audio", "text"]));
        let tools = sess["session"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for required in [
            "draw_guide",
            "clear_guide",
            "act_element",
            "click_target",
            "instant_action",
            "inspect_screen",
            "delegate_task",
        ] {
            assert!(names.contains(&required), "missing OpenAI tool {required}");
        }

        let append = build_openai_audio_append_json(&[5, 6]);
        assert_eq!(append["type"], "input_audio_buffer.append");
        assert_eq!(append["audio"], BASE64.encode([5, 6]));

        let out = build_openai_tool_output_json("fc_1", "berhasil");
        assert_eq!(out["type"], "conversation.item.create");
        assert_eq!(out["item"]["type"], "function_call_output");
        assert_eq!(out["item"]["call_id"], "fc_1");
        assert_eq!(out["item"]["output"], "berhasil");

        let b64 = BASE64.encode([0x01u8, 0x02, 0x03, 0x04]);
        assert_eq!(
            parse_openai_server_event(&format!(
                r#"{{"type":"response.audio.delta","delta":"{b64}"}}"#
            )),
            OpenAiServerEvent::AudioDelta24k(vec![0x01, 0x02, 0x03, 0x04])
        );
        assert_eq!(
            parse_openai_server_event(r#"{"type":"input_audio_buffer.speech_started"}"#),
            OpenAiServerEvent::SpeechStarted
        );
        assert_eq!(
            parse_openai_server_event(
                r#"{"type":"response.audio_transcript.delta","delta":"Siap"}"#
            ),
            OpenAiServerEvent::TranscriptDelta("Siap".to_string())
        );
        assert_eq!(
            parse_openai_server_event(
                r#"{"type":"response.function_call_arguments.done","call_id":"fc_9","name":"click_target","arguments":"{\"target\":\"Simpan\"}"}"#
            ),
            OpenAiServerEvent::FunctionCall {
                call_id: "fc_9".to_string(),
                name: "click_target".to_string(),
                args: json!({"target": "Simpan"}),
            }
        );
        assert_eq!(
            parse_openai_server_event(r#"{"type":"response.done"}"#),
            OpenAiServerEvent::ResponseDone
        );
        assert_eq!(
            parse_openai_server_event(
                r#"{"type":"error","error":{"message":"invalid api key"}}"#
            ),
            OpenAiServerEvent::Error("invalid api key".to_string())
        );
    }

    #[test]
    fn hybrid_setup_exposes_router_task_tool_and_stop_flips_cancel_flag() {
        let setup = build_gemini_setup_json_ext(
            "gemini-2.5-flash-native-audio-preview-12-2025",
            "Aoede",
            "Hybrid prompt",
            true,
        );
        let decls = setup["setup"]["tools"][0]["functionDeclarations"]
            .as_array()
            .unwrap();
        let names: Vec<&str> = decls.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(
            names,
            vec!["run_desktop_task", "clear_guide", "end_conversation"]
        );

        let non_hybrid = build_gemini_setup_json_ext(
            DEFAULT_GEMINI_LIVE_MODEL,
            "Aoede",
            "Non-hybrid prompt",
            false,
        );
        let nh_names: Vec<&str> = non_hybrid["setup"]["tools"][0]["functionDeclarations"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|d| d["name"].as_str())
            .collect();
        assert!(nh_names.contains(&"end_conversation"));

        for hybrid in [false, true] {
            let oai = build_openai_session_update_json_ext("alloy", "Sys", hybrid);
            let oai_names: Vec<&str> = oai["session"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["name"].as_str())
                .collect();
            assert!(oai_names.contains(&"end_conversation"));
        }

        let ctrl = RealtimeLiveController::new();
        let flag = ctrl.current_stop_flag();
        assert!(!flag.load(Ordering::SeqCst));
        ctrl.stop();
        assert!(flag.load(Ordering::SeqCst));
        assert!(!ctrl.is_active());
    }

    #[test]
    fn gemini_live_schemas_have_no_empty_object_properties_or_nested_arrays_and_keep_live_model() {
        fn validate_gemini_schema(path: &str, node: &Value) {
            let Some(obj) = node.as_object() else { return };
            match obj.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                "object" => {
                    let props = obj
                        .get("properties")
                        .and_then(|v| v.as_object())
                        .unwrap_or_else(|| panic!("{path}: missing properties"));
                    assert!(!props.is_empty(), "{path}: Gemini rejects type=object with empty properties");
                    for (k, child) in props {
                        validate_gemini_schema(&format!("{path}.{k}"), child);
                    }
                }
                "array" => {
                    let items = obj
                        .get("items")
                        .and_then(|v| v.as_object())
                        .unwrap_or_else(|| panic!("{path}: missing items"));
                    let item_ty = items.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    assert!(!item_ty.is_empty(), "{path}.items: missing type");
                    assert_ne!(item_ty, "array", "{path}.items: nested array not allowed for Gemini");
                    validate_gemini_schema(&format!("{path}.items"), obj.get("items").unwrap());
                }
                _ => {}
            }
        }

        // Current Gemini Live model must stay untouched
        assert_eq!(
            DEFAULT_GEMINI_LIVE_MODEL,
            "gemini-2.5-flash-native-audio-preview-12-2025"
        );

        for hybrid in [false, true] {
            let setup = build_gemini_setup_json_ext(DEFAULT_GEMINI_LIVE_MODEL, "Aoede", "Sys", hybrid);
            let decls = setup["setup"]["tools"][0]["functionDeclarations"]
                .as_array()
                .unwrap();
            for d in decls {
                let name = d["name"].as_str().unwrap();
                if let Some(params) = d.get("parameters") {
                    validate_gemini_schema(name, params);
                }
            }
            if !hybrid {
                let names: Vec<&str> = decls.iter().filter_map(|d| d["name"].as_str()).collect();
                assert!(names.contains(&"open_app"));
                assert!(names.contains(&"open_tab"));
            }
        }
    }

    #[test]
    fn transient_error_classification_and_friendly_messages() {
        assert!(is_transient_live_ws_error(
            "Gagal mengirim audio: IO error: A connection attempt failed because the connected party did not properly respond (os error 10060)"
        ));
        assert!(is_transient_live_ws_error("ConnectionClosed"));
        assert!(is_transient_live_ws_error("ws_close code=Normal"));
        assert!(!is_transient_live_ws_error("WebSocket handshake gagal: HTTP error: 401 Unauthorized"));
        assert!(!is_transient_live_ws_error("404 Not Found"));

        let friendly = format_live_error_friendly(
            "Gagal mengirim audio: IO error: A connection attempt failed ... (os error 10060)",
        );
        assert!(friendly.contains("timeout"));
        assert!(friendly.chars().count() < 80);

        let cc = build_gemini_client_text_json("Selesai buka Gmail");
        assert_eq!(cc["clientContent"]["turnComplete"], true);
        assert_eq!(
            cc["clientContent"]["turns"][0]["parts"][0]["text"],
            "Selesai buka Gmail"
        );

        let clipped = clip_dive_pill_text("Pesan sudah berhasil dikirim ke Gian melalui ZapFast sekarang.", 110);
        assert_eq!(clipped, "Pesan sudah berhasil dikirim ke Gian melalui ZapFast sekarang.");
    }

    /// Whether the voice model of the real app calls the tool instead of only saying so. Text only: no
    /// microphone, no screen, and nothing is executed. `-- --ignored live_voice_calls --nocapture`
    #[test]
    #[ignore]
    fn live_voice_calls_the_tool_before_claiming_anything() {
        let real = std::path::PathBuf::from(std::env::var("APPDATA").unwrap()).join("SelaBar").join("store.json");
        let all: Value = serde_json::from_str(&std::fs::read_to_string(real).unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("selabar-live-voice-{}", std::process::id()));
        let store = StoreManager::new_in_dir(&dir);
        let mut settings = all["settings"].clone();
        settings["realtimeUseRouterExecutor"] = json!(true);
        settings["diveMode"] = json!(false);
        store.set(None, "settings", settings);
        let mut ws = open_live_ws_and_setup(
            false, "gemini", &store.read_gemini_api_key(None), &store.get_settings().realtime_model, "Aoede",
            &build_live_system_prompt(&store), true, false, &Arc::new(Mutex::new(None)), false,
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let mut failures = Vec::new();
        for ask in ["buka phi browser", "buka github", "sekarang buka repo selabar", "buka youtube terus putar mix saya", "buka github lagi"] {
            ws.send(Message::Text(build_gemini_client_text_json(ask).to_string().into())).unwrap();
            let (mut before, mut after, mut calls) = (String::new(), String::new(), Vec::new());
            let until = Instant::now() + Duration::from_secs(15);
            'turn: while Instant::now() < until {
                let raw = match ws.read() {
                    Ok(Message::Text(t)) => t.to_string(),
                    Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).to_string(),
                    Ok(Message::Close(c)) => panic!("ditutup: {c:?}"),
                    _ => continue,
                };
                for ev in parse_gemini_server_events(&raw) {
                    match ev {
                        GeminiServerEvent::Transcript(t) if calls.is_empty() => before.push_str(&t),
                        GeminiServerEvent::Transcript(t) => after.push_str(&t),
                        GeminiServerEvent::ToolCalls(c) => {
                            for (id, name, args) in c {
                                calls.push(format!("{name} {args}"));
                                // A task that takes a while, as in real use.
                                std::thread::sleep(Duration::from_secs(2));
                                let out = build_gemini_tool_response_json(&id, &name, "Selesai, halamannya sudah terbuka.");
                                ws.send(Message::Text(out.to_string().into())).unwrap();
                            }
                        }
                        GeminiServerEvent::TurnComplete => break 'turn,
                        _ => {}
                    }
                }
            }
            println!("{ask:36} tool={calls:?}\n   sebelum={before:?} sesudah={after:?}");
            if calls.len() != 1 || !calls[0].starts_with("run_desktop_task") {
                failures.push(format!("{ask}: {calls:?} {before}"));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn auto_close_state_covers_all_seven_requirements() {
        // 1a. Model calls end_conversation BEFORE speaking -> requests single farewell, allows audio/text.
        let mut s = AutoCloseState::default();
        assert_eq!(
            s.evaluate(AutoCloseCheck { now_ms: 1_000, ..Default::default() }),
            AutoCloseAction::KeepOpen
        );
        assert_eq!(
            s.on_end_conversation_call(1_000, 0, false, false, false),
            EndCallDecision::RequestSingleFarewell
        );
        assert!(s.on_model_audio(1_100));
        assert!(s.on_model_transcript(1_120));
        // 2a. Does NOT close before turn complete or while audio is still playing / queued.
        assert_eq!(
            s.evaluate(AutoCloseCheck {
                now_ms: 1_200,
                is_playing_audio: true,
                playback_queue_len: 4_800,
                last_audio_ms: 1_190,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        s.on_turn_complete(1_300);
        // Still playing audio -> must stay pending!
        assert_eq!(
            s.evaluate(AutoCloseCheck {
                now_ms: 1_400,
                is_playing_audio: true,
                playback_queue_len: 1_200,
                last_audio_ms: 1_390,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        // Playback ring emptied at 1_500ms, still inside 250ms post-audio tail at 1_650ms.
        assert_eq!(
            s.evaluate(AutoCloseCheck {
                now_ms: 1_650,
                is_playing_audio: false,
                playback_queue_len: 0,
                last_audio_ms: 1_500,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        // After post-audio tail -> closes cleanly!
        assert_eq!(
            s.evaluate(AutoCloseCheck {
                now_ms: 1_760,
                is_playing_audio: false,
                playback_queue_len: 0,
                last_audio_ms: 1_500,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::CloseNow
        );

        // 1b. Model ALREADY spoke farewell BEFORE calling tool -> suppresses duplicate speech, lets queued audio finish.
        assert!(already_spoke_farewell_in_turn("Sama-sama, sampai nanti.", 12_000, false));
        assert!(!already_spoke_farewell_in_turn("Terima kasih!", 0, false));
        assert!(already_spoke_farewell_in_turn("Terima kasih!", 0, true));
        assert!(already_spoke_farewell_in_turn("", 48_000, false));
        assert!(!already_spoke_farewell_in_turn("", 0, false));
        let mut s2 = AutoCloseState::default();
        assert_eq!(
            s2.on_end_conversation_call(2_000, 0, false, true, true),
            EndCallDecision::AlreadySpokeFarewell
        );
        assert!(!s2.on_model_audio(2_100));
        assert!(!s2.on_model_transcript(2_120));
        // Still drains already-queued audio before closing.
        assert_eq!(
            s2.evaluate(AutoCloseCheck {
                now_ms: 2_300,
                is_playing_audio: true,
                playback_queue_len: 2_400,
                last_audio_ms: 2_290,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        s2.on_turn_complete(2_400);
        assert_eq!(
            s2.evaluate(AutoCloseCheck {
                now_ms: 2_700,
                is_playing_audio: false,
                playback_queue_len: 0,
                last_audio_ms: 2_420,
                ..Default::default()
            }),
            AutoCloseAction::CloseNow
        );

        // 2b. Silent model safety timeout (never hangs if model emits no audio and no TurnComplete).
        let mut s3 = AutoCloseState::default();
        assert_eq!(
            s3.on_end_conversation_call(3_000, 0, false, false, false),
            EndCallDecision::RequestSingleFarewell
        );
        assert_eq!(
            s3.evaluate(AutoCloseCheck { now_ms: 7_500, ..Default::default() }),
            AutoCloseAction::Pending
        );
        assert_eq!(
            s3.evaluate(AutoCloseCheck { now_ms: 8_100, ..Default::default() }),
            AutoCloseAction::CloseNow
        );

        // 2c. Dive mode (silent): displays text briefly before closing.
        let mut s4 = AutoCloseState::default();
        s4.on_end_conversation_call(4_000, 0, false, false, false);
        s4.on_model_transcript(4_100);
        s4.on_turn_complete(4_200);
        assert_eq!(
            s4.evaluate(AutoCloseCheck {
                now_ms: 5_000,
                dive_mode: true,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        assert_eq!(
            s4.evaluate(AutoCloseCheck {
                now_ms: 5_850,
                dive_mode: true,
                has_farewell_text: true,
                ..Default::default()
            }),
            AutoCloseAction::CloseNow
        );

        // 3. User speaks again before close -> cancels pending close and continues serving.
        let mut s5 = AutoCloseState::default();
        s5.on_end_conversation_call(5_000, 0, false, false, false);
        assert!(s5.is_pending());
        assert!(s5.on_user_spoke());
        assert!(!s5.is_pending());
        assert_eq!(
            s5.evaluate(AutoCloseCheck { now_ms: 15_000, ..Default::default() }),
            AutoCloseAction::KeepOpen
        );

        // 4. Desktop task already in flight -> NEVER cancelled, waits for task delivery + model turn + audio drain.
        let mut s6 = AutoCloseState::default();
        assert_eq!(
            s6.on_end_conversation_call(6_000, 1, false, false, false),
            EndCallDecision::DeferredForActiveTask
        );
        // Even 10s later while task is still running, MUST remain Pending (no timeout kill!).
        assert_eq!(
            s6.evaluate(AutoCloseCheck {
                now_ms: 16_000,
                active_desktop_tasks: 1,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        // Task finishes & result delivered to model at 17_000ms.
        s6.on_all_tasks_delivered(17_000);
        assert_eq!(
            s6.evaluate(AutoCloseCheck {
                now_ms: 17_500,
                active_desktop_tasks: 0,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        assert!(s6.on_model_audio(17_600));
        s6.on_turn_complete(18_000);
        assert_eq!(
            s6.evaluate(AutoCloseCheck {
                now_ms: 18_300,
                active_desktop_tasks: 0,
                is_playing_audio: false,
                playback_queue_len: 0,
                last_audio_ms: 18_020,
                ..Default::default()
            }),
            AutoCloseAction::CloseNow
        );

        // 5. Same-batch action tool ("makasih, sekarang buka youtube") -> declined, stays open.
        let mut s7 = AutoCloseState::default();
        assert_eq!(
            s7.on_end_conversation_call(7_000, 0, true, false, false),
            EndCallDecision::DeclinedWithAction
        );
        assert!(!s7.is_pending());
        assert_eq!(
            s7.evaluate(AutoCloseCheck { now_ms: 20_000, ..Default::default() }),
            AutoCloseAction::KeepOpen
        );

        // 6. OpenAI response.done / empty turnComplete right after tool call must NOT close early:
        // tool call -> empty turn complete -> 2s later still Pending -> audio -> turn complete -> drain -> CloseNow.
        let mut s8 = AutoCloseState::default();
        assert_eq!(
            s8.on_end_conversation_call(10_000, 0, false, false, false),
            EndCallDecision::RequestSingleFarewell
        );
        s8.on_turn_complete(10_050);
        assert_eq!(
            s8.evaluate(AutoCloseCheck {
                now_ms: 12_050,
                is_playing_audio: false,
                playback_queue_len: 0,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        assert!(s8.on_model_audio(12_200));
        s8.on_turn_complete(12_500);
        assert_eq!(
            s8.evaluate(AutoCloseCheck {
                now_ms: 12_600,
                is_playing_audio: true,
                playback_queue_len: 1_200,
                last_audio_ms: 12_580,
                ..Default::default()
            }),
            AutoCloseAction::Pending
        );
        assert_eq!(
            s8.evaluate(AutoCloseCheck {
                now_ms: 12_900,
                is_playing_audio: false,
                playback_queue_len: 0,
                last_audio_ms: 12_600,
                ..Default::default()
            }),
            AutoCloseAction::CloseNow
        );

        // 6b. Same empty turnComplete right after on_all_tasks_delivered stays Pending, and a totally silent model still closes at the 5s timeout.
        let mut s9 = AutoCloseState::default();
        assert_eq!(
            s9.on_end_conversation_call(20_000, 1, false, false, false),
            EndCallDecision::DeferredForActiveTask
        );
        s9.on_all_tasks_delivered(22_000);
        s9.on_turn_complete(22_050);
        assert_eq!(
            s9.evaluate(AutoCloseCheck { now_ms: 24_050, ..Default::default() }),
            AutoCloseAction::Pending
        );
        assert_eq!(
            s9.evaluate(AutoCloseCheck { now_ms: 26_900, ..Default::default() }),
            AutoCloseAction::Pending
        );
        assert_eq!(
            s9.evaluate(AutoCloseCheck { now_ms: 27_050, ..Default::default() }),
            AutoCloseAction::CloseNow
        );
    }

    /// Live Gemini Live test for auto-close after goodbye: 8 goodbye + 8 non-goodbye phrases,
    /// 2 rounds, tested in both hybrid and non-hybrid modes. Text-only (no mic, no screen, no execution).
    /// Run with: `cargo test --offline --lib live_voice_auto_close_after_goodbye -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_voice_auto_close_after_goodbye() {
        let real = std::path::PathBuf::from(std::env::var("APPDATA").unwrap())
            .join("SelaBar")
            .join("store.json");
        let all: Value = serde_json::from_str(&std::fs::read_to_string(real).unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("selabar-live-bye-{}", std::process::id()));
        let store = StoreManager::new_in_dir(&dir);

        let non_goodbyes = [
            "makasih, sekarang buka youtube",
            "tutup tab ini",
            "matikan musiknya",
            "udah belum?",
            "stop lagunya",
            "bilang makasih ke Budi di WhatsApp",
            "oke, sekarang buka github",
            "tab apa aja yang lagi kebuka?",
        ];
        let goodbyes = [
            "makasih",
            "terima kasih banyak ya",
            "udah itu aja",
            "cukup dulu ya",
            "dadah",
            "sampai jumpa",
            "thanks, that's all",
            "bye",
        ];

        let mut failures: Vec<String> = Vec::new();
        let mut total_checks = 0usize;

        for hybrid in [true, false] {
            let mode_label = if hybrid { "hybrid" } else { "non-hybrid" };
            let mut settings = all["settings"].clone();
            settings["realtimeUseRouterExecutor"] = json!(hybrid);
            settings["diveMode"] = json!(false);
            store.set(None, "settings", settings);
            let api_key = store.read_gemini_api_key(None);
            let model = normalize_gemini_live_model(&store.get_settings().realtime_model);
            let sys_prompt = build_live_system_prompt(&store);

            for round in 1..=2 {
                println!("\n=== MODE={mode_label} ROUND={round} ===");
                for idx in 0..non_goodbyes.len() {
                    let non_bye = non_goodbyes[idx];
                    let bye = goodbyes[idx];

                    let mut ws = match open_live_ws_and_setup(
                        false,
                        "gemini",
                        &api_key,
                        &model,
                        "Aoede",
                        &sys_prompt,
                        hybrid,
                        false,
                        &Arc::new(Mutex::new(None)),
                        false,
                    ) {
                        Ok(w) => w,
                        Err(e) => {
                            let msg = format!("[{mode_label} r{round} #{idx}] connect failed: {e}");
                            println!("ERR {msg}");
                            failures.push(msg);
                            continue;
                        }
                    };

                    // Wait for setupComplete
                    let setup_until = Instant::now() + Duration::from_secs(8);
                    while Instant::now() < setup_until {
                        let raw = match ws.read() {
                            Ok(Message::Text(t)) => t.to_string(),
                            Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).to_string(),
                            Ok(Message::Ping(p)) => {
                                let _ = ws.send(Message::Pong(p));
                                continue;
                            }
                            _ => continue,
                        };
                        if parse_gemini_server_events(&raw)
                            .iter()
                            .any(|e| matches!(e, GeminiServerEvent::SetupComplete))
                        {
                            break;
                        }
                    }

                    // Helper to run one text turn on the open Gemini Live WS.
                    let run_turn = |ws: &mut WebSocket<TlsStream<TcpStream>>,
                                    prompt_text: &str,
                                    is_bye_turn: bool|
                     -> Result<(Vec<String>, String, String, usize, usize), String> {
                        ws.send(Message::Text(
                            build_gemini_client_text_json(prompt_text).to_string().into(),
                        ))
                        .map_err(|e| format!("send err: {e}"))?;
                        let mut calls: Vec<String> = Vec::new();
                        let mut before = String::new();
                        let mut after = String::new();
                        let mut turn_audio_before: usize = 0;
                        let mut turn_audio_after: usize = 0;
                        let mut last_audio_ms: u64 = 0;
                        let mut ac = AutoCloseState::default();
                        let until = Instant::now() + Duration::from_secs(18);
                        'turn: while Instant::now() < until {
                            if is_bye_turn && ac.is_pending() {
                                let action = ac.evaluate(AutoCloseCheck {
                                    now_ms: now_epoch_ms(),
                                    active_desktop_tasks: 0,
                                    is_playing_audio: false,
                                    playback_queue_len: 0,
                                    last_audio_ms,
                                    dive_mode: false,
                                    has_farewell_text: !before.trim().is_empty()
                                        || !after.trim().is_empty(),
                                });
                                if action == AutoCloseAction::CloseNow {
                                    break 'turn;
                                }
                            }
                            let raw = match ws.read() {
                                Ok(Message::Text(t)) => t.to_string(),
                                Ok(Message::Binary(b)) => String::from_utf8_lossy(&b).to_string(),
                                Ok(Message::Ping(p)) => {
                                    let _ = ws.send(Message::Pong(p));
                                    continue;
                                }
                                Ok(Message::Close(c)) => return Err(format!("ws closed: {c:?}")),
                                Err(tungstenite::Error::Io(ref e))
                                    if e.kind() == ErrorKind::TimedOut
                                        || e.kind() == ErrorKind::WouldBlock =>
                                {
                                    continue;
                                }
                                Err(e) => return Err(format!("read err: {e}")),
                                _ => continue,
                            };
                            for ev in parse_gemini_server_events(&raw) {
                                match ev {
                                    GeminiServerEvent::AudioPcm24k(pcm) => {
                                        let now_ms = now_epoch_ms();
                                        if ac.on_model_audio(now_ms) {
                                            last_audio_ms = now_ms;
                                            if calls.is_empty() {
                                                turn_audio_before += pcm.len();
                                            } else {
                                                turn_audio_after += pcm.len();
                                            }
                                        }
                                    }
                                    GeminiServerEvent::Transcript(t) => {
                                        if ac.on_model_transcript(now_epoch_ms()) {
                                            if calls.is_empty() {
                                                before.push_str(&t);
                                            } else {
                                                after.push_str(&t);
                                            }
                                        }
                                    }
                                    GeminiServerEvent::ToolCalls(c) => {
                                        let has_action = c
                                            .iter()
                                            .any(|(_, n, _)| !is_end_conversation_tool(n));
                                        for (id, name, args) in c {
                                            calls.push(format!("{name} {args}"));
                                            let reply_out = if is_end_conversation_tool(&name) {
                                                let already = already_spoke_farewell_in_turn(
                                                    &before,
                                                    turn_audio_before,
                                                    false,
                                                );
                                                let dec = ac.on_end_conversation_call(
                                                    now_epoch_ms(),
                                                    0,
                                                    has_action,
                                                    already,
                                                    turn_audio_before > 0,
                                                );
                                                end_conversation_tool_response(dec)
                                            } else {
                                                "Selesai."
                                            };
                                            let out = build_gemini_tool_response_json(
                                                &id, &name, reply_out,
                                            );
                                            ws.send(Message::Text(out.to_string().into()))
                                                .map_err(|e| format!("tool send err: {e}"))?;
                                        }
                                    }
                                    GeminiServerEvent::TurnComplete => {
                                        if is_bye_turn && ac.is_pending() {
                                            ac.on_turn_complete(now_epoch_ms());
                                        } else {
                                            break 'turn;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Ok((calls, before, after, turn_audio_before, turn_audio_after))
                    };

                    // Turn 1: non-goodbye (must NOT call end_conversation)
                    total_checks += 1;
                    match run_turn(&mut ws, non_bye, false) {
                        Ok((calls, before, after, ab, aa)) => {
                            let called_end = calls
                                .iter()
                                .any(|c| c.starts_with(AUTO_CLOSE_TOOL_NAME));
                            let ok = !called_end;
                            println!(
                                "[{mode_label:10} r{round} NON-BYE] {:38} ok={ok:<5} calls={calls:?} before={before:?} after={after:?} audio=({ab},{aa})",
                                non_bye
                            );
                            if !ok {
                                failures.push(format!(
                                    "[{mode_label} r{round} NON-BYE] '{non_bye}' unexpectedly called end_conversation: calls={calls:?} before={before:?} after={after:?}"
                                ));
                            }
                        }
                        Err(e) => {
                            let msg = format!("[{mode_label} r{round} NON-BYE] '{non_bye}' error: {e}");
                            println!("ERR {msg}");
                            failures.push(msg);
                            let _ = ws.close(None);
                            continue;
                        }
                    }

                    // Turn 2: goodbye (MUST call end_conversation once and speak a closing reply)
                    total_checks += 1;
                    match run_turn(&mut ws, bye, true) {
                        Ok((calls, before, after, ab, aa)) => {
                            let end_count = calls
                                .iter()
                                .filter(|c| c.starts_with(AUTO_CLOSE_TOOL_NAME))
                                .count();
                            let other_count = calls.len().saturating_sub(end_count);
                            let has_reply = ab > 0 || aa > 0;
                            let ok = end_count == 1 && other_count == 0 && has_reply;
                            println!(
                                "[{mode_label:10} r{round} GOODBYE] {:38} ok={ok:<5} calls={calls:?} before={before:?} after={after:?} audio=({ab},{aa})",
                                bye
                            );
                            if !ok {
                                failures.push(format!(
                                    "[{mode_label} r{round} GOODBYE] '{bye}' failed: end_count={end_count} other_count={other_count} has_reply={has_reply} calls={calls:?} before={before:?} after={after:?}"
                                ));
                            }
                        }
                        Err(e) => {
                            let msg = format!("[{mode_label} r{round} GOODBYE] '{bye}' error: {e}");
                            println!("ERR {msg}");
                            failures.push(msg);
                        }
                    }

                    let _ = ws.close(None);
                }
            }
        }

        let _ = std::fs::remove_dir_all(&dir);
        println!(
            "\nSUMMARY: total_checks={total_checks}, passed={}, failed={}",
            total_checks.saturating_sub(failures.len()),
            failures.len()
        );
        assert!(failures.is_empty(), "{failures:#?}");
    }
}

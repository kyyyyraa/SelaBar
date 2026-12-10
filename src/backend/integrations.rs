use crate::backend::store::StoreManager;
use crate::events::{OpenBotAgentInfo, OpenBotChannelInfo, OpenBotChatMessage};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct OpenBotProbeInfo {
    pub ok: bool,
    pub resolved_url: String,
    pub agents: Vec<(String, String)>,
    pub default_agent_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Default)]
pub struct OpenBotWorkspaceSnapshot {
    pub agents: Vec<OpenBotAgentInfo>,
    pub channels: Vec<OpenBotChannelInfo>,
}

fn integration_http_client(is_local: bool, timeout_secs: u64) -> Result<reqwest::Client, String> {
    if is_local && timeout_secs <= 6 {
        static FAST_LOCAL: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
        return FAST_LOCAL
            .get_or_init(|| {
                reqwest::Client::builder()
                    .connect_timeout(Duration::from_secs(3))
                    .timeout(Duration::from_secs(6))
                    .no_proxy()
                    .build()
                    .map_err(|e| e.to_string())
            })
            .clone();
    }
    let mut b = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(if is_local { 4 } else { 8 }))
        .timeout(Duration::from_secs(timeout_secs));
    if is_local {
        b = b.no_proxy();
    }
    b.build().map_err(|e| e.to_string())
}

fn openbot_data_dir() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("OpenBot"))
}

fn openbot_automation_dir() -> Option<PathBuf> {
    Some(openbot_data_dir()?.join("automation"))
}

pub fn openbot_db_path() -> Option<PathBuf> {
    let p = openbot_data_dir()?.join("openbot.db");
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

fn stable_openbot_index(value: &str, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let mut hash: u32 = 2166136261;
    for unit in value.encode_utf16() {
        hash ^= unit as u32;
        hash = hash.wrapping_mul(16777619);
    }
    (hash as usize) % len
}

/// Resolves an OpenBot bot's exact hex color using OpenBot's Bloub avatar algorithm.
pub fn resolve_openbot_avatar_hex(
    seed: &str,
    hue: Option<i32>,
    explicit_color: Option<&str>,
) -> String {
    if let Some(c) = explicit_color {
        let t = c.trim();
        if t.starts_with('#') && (t.len() == 7 || t.len() == 4) {
            return t.to_ascii_lowercase();
        }
    }
    if let Some(h) = hue {
        let hex = match h {
            0 => Some("#e8483f"),
            30 => Some("#f08a24"),
            55 => Some("#f0b429"),
            100 => Some("#8ece34"),
            150 => Some("#3ecf8e"),
            185 => Some("#2fbfa0"),
            215 => Some("#3b93f0"),
            245 => Some("#5d67ee"),
            280 => Some("#8b5cf6"),
            320 => Some("#e152b0"),
            _ => None,
        };
        if let Some(hhex) = hex {
            return hhex.to_string();
        }
    }
    const AUTOMATIC_COLORS: [&str; 8] = [
        "#e8483f", // rouge
        "#f08a24", // orange
        "#f0b429", // ambre
        "#3ecf8e", // vert
        "#2fbfa0", // turquoise
        "#3b93f0", // bleu
        "#8b5cf6", // violet
        "#e152b0", // rose
    ];
    let key = format!("{}:color", seed);
    let idx = stable_openbot_index(&key, AUTOMATIC_COLORS.len());
    AUTOMATIC_COLORS[idx].to_string()
}

/// Returns true when the OpenBot seed maps to a wider capsule/pill silhouette rather than a rounder blob.
pub fn openbot_avatar_shape_is_pill(seed: &str) -> bool {
    const SHAPES: [&str; 11] = [
        "cercle", "galet", "squircle", "capsule", "triangle", "hexagone",
        "nuage", "goutte", "carre", "losange", "pentagone",
    ];
    const ALT: [&str; 10] = [
        "cercle", "galet", "squircle", "capsule", "triangle", "hexagone",
        "nuage", "carre", "losange", "pentagone",
    ];
    let raw = SHAPES[stable_openbot_index(&format!("{}:shape", seed), SHAPES.len())];
    let resolved = if raw == "goutte" {
        ALT[stable_openbot_index(&format!("{}:shape:replacement", seed), ALT.len())]
    } else {
        raw
    };
    matches!(resolved, "capsule" | "galet" | "nuage" | "squircle")
}

/// Checks OpenBot's local SQLite projection to detect whether SelaBar's MCP server is registered & enabled.
pub fn read_openbot_mcp_connected_from_path(db_path: &Path, port: u16) -> bool {
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_millis(600));
    let Ok(mut stmt) = conn.prepare("SELECT name, enabled, url FROM projection_mcp_servers") else {
        return false;
    };
    let p_lo = format!("127.0.0.1:{}/mcp", port);
    let p_loc = format!("localhost:{}/mcp", port);
    let Ok(rows) = stmt.query_map([], |row| {
        let name: String = row.get::<_, Option<String>>(0)?.unwrap_or_default();
        let enabled: i64 = row.get::<_, Option<i64>>(1)?.unwrap_or(1);
        let url: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        Ok((name, enabled, url))
    }) else {
        return false;
    };
    for (name, enabled, url) in rows.flatten() {
        if enabled == 0 {
            continue;
        }
        let n_low = name.to_ascii_lowercase();
        let u_low = url.to_ascii_lowercase();
        if n_low.contains("selabar")
            || u_low.contains(&p_lo)
            || u_low.contains(&p_loc)
            || (u_low.contains("127.0.0.1:") && u_low.contains("/mcp") && n_low.contains("sela"))
        {
            return true;
        }
    }
    false
}

pub fn read_openbot_mcp_connected(port: u16) -> bool {
    let Some(path) = openbot_db_path() else {
        return false;
    };
    read_openbot_mcp_connected_from_path(&path, port)
}

/// Focuses or launches OpenBot Desktop cleanly without blocking the UI thread.
pub fn focus_or_launch_openbot() {
    std::thread::spawn(|| {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let exe = PathBuf::from(local)
                .join("Programs")
                .join("OpenBot")
                .join("OpenBot.exe");
            if exe.is_file() {
                crate::backend::system::open_path(&exe.to_string_lossy());
                return;
            }
        }
        let _ = crate::backend::system::launch_app("", "OpenBot");
    });
}

fn is_loopback_url(url: &str) -> bool {
    crate::logic::router::is_local_loopback_url(url)
}

/// Resolves OpenBot base URL & Bearer token from SelaBar settings, falling back to OpenBot's
/// local automation files (`%APPDATA%\OpenBot\automation\{url,token}`) when unset.
pub fn resolve_openbot_connection(store: &StoreManager) -> (String, String) {
    let s = store.get_settings();
    let mut url = s.openbot_url.trim().trim_end_matches('/').to_string();
    let mut token = store.read_openbot_token(None).trim().to_string();

    if let Some(auto_dir) = openbot_automation_dir() {
        if url.is_empty() || url == "http://127.0.0.1:4800" {
            if let Ok(raw_url) = std::fs::read_to_string(auto_dir.join("url")) {
                let t = raw_url.trim().trim_end_matches('/');
                if !t.is_empty() {
                    url = t.to_string();
                }
            }
        }
        if token.is_empty() {
            if let Ok(raw_tok) = std::fs::read_to_string(auto_dir.join("token")) {
                let t = raw_tok.trim();
                if !t.is_empty() {
                    token = t.to_string();
                }
            }
        }
    }

    if url.is_empty() {
        url = "http://127.0.0.1:4800".to_string();
    }
    (url, token)
}

pub(crate) fn parse_openbot_agents_json(v: &Value) -> Vec<(String, String)> {
    let arr = if let Some(a) = v.as_array() {
        a.as_slice()
    } else if let Some(a) = v.get("agents").and_then(|x| x.as_array()) {
        a.as_slice()
    } else {
        &[]
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item.get("id").and_then(|x| x.as_str()) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        let name = item
            .get("name")
            .and_then(|x| x.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        out.push((id.to_string(), name.to_string()));
    }
    out
}

pub(crate) fn parse_openbot_delivery_json(v: &Value) -> (String, Option<String>, Option<String>) {
    let status = v
        .get("status")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let answer = v
        .get("answer")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let err = v
        .get("error")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    (status, answer, err)
}

fn percent_encode_seg(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for b in seg.as_bytes() {
        let ch = *b as char;
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Read-only inspection of OpenBot's local SQLite projections (`projection_agents`, `projection_channels`).
pub fn read_openbot_workspace_from_path(db_path: &Path) -> OpenBotWorkspaceSnapshot {
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return OpenBotWorkspaceSnapshot::default();
    };
    let _ = conn.busy_timeout(Duration::from_millis(800));

    let mut agents = Vec::new();
    if let Ok(mut stmt) = conn.prepare(
        "SELECT agent_id, thread_id, model, agent_json FROM projection_agents ORDER BY sort_order ASC, updated_at DESC",
    ) {
        if let Ok(rows) = stmt.query_map([], |row| {
            let aid: String = row.get(0)?;
            let tid: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            let model: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
            let raw: String = row.get::<_, Option<String>>(3)?.unwrap_or_default();
            Ok((aid, tid, model, raw))
        }) {
            for item in rows.flatten() {
                let (aid, tid, model, raw) = item;
                let parsed: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                let name = parsed
                    .get("name")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&aid)
                    .to_string();
                let description = parsed
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let resolved_tid = if !tid.is_empty() {
                    tid
                } else {
                    parsed
                        .get("threadId")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string()
                };
                let avatar_seed = parsed
                    .get("avatarSeed")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&aid)
                    .to_string();
                let avatar_hue = parsed
                    .get("avatarHue")
                    .and_then(|v| v.as_i64())
                    .map(|n| n as i32);
                let explicit_col = parsed
                    .get("avatarColor")
                    .and_then(|v| v.as_str());
                let avatar_color =
                    resolve_openbot_avatar_hex(&avatar_seed, avatar_hue, explicit_col);
                let avatar_url = parsed
                    .get("avatarUrl")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                agents.push(OpenBotAgentInfo {
                    id: aid,
                    name,
                    model,
                    description,
                    thread_id: resolved_tid,
                    avatar_seed,
                    avatar_hue,
                    avatar_color,
                    avatar_url,
                });
            }
        }
    }

    let mut channels = Vec::new();
    if let Ok(mut stmt) = conn.prepare("SELECT channel_id, channel_json FROM projection_channels") {
        if let Ok(rows) = stmt.query_map([], |row| {
            let cid: String = row.get(0)?;
            let raw: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
            Ok((cid, raw))
        }) {
            for item in rows.flatten() {
                let (cid, raw) = item;
                let parsed: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
                let name = parsed
                    .get("name")
                    .and_then(|v| v.as_str())
                    .or_else(|| parsed.get("title").and_then(|v| v.as_str()))
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&cid)
                    .to_string();
                let lead_agent_id = parsed
                    .get("leadAgentId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let member_ids: Vec<String> = parsed
                    .get("members")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|m| {
                                m.get("agentId")
                                    .or_else(|| m.get("id"))
                                    .and_then(|x| x.as_str())
                                    .map(|s| s.trim().to_string())
                                    .filter(|s| !s.is_empty())
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                channels.push(OpenBotChannelInfo {
                    id: cid,
                    name,
                    member_ids,
                    lead_agent_id,
                });
            }
        }
    }

    OpenBotWorkspaceSnapshot { agents, channels }
}

pub fn read_openbot_workspace() -> OpenBotWorkspaceSnapshot {
    let Some(path) = openbot_db_path() else {
        return OpenBotWorkspaceSnapshot::default();
    };
    read_openbot_workspace_from_path(&path)
}

/// Reads recent visible messages from an OpenBot direct agent thread (read-only).
pub fn read_openbot_agent_messages_from_path(
    db_path: &Path,
    thread_id: &str,
    agent_name: &str,
    limit: usize,
) -> Vec<OpenBotChatMessage> {
    if thread_id.trim().is_empty() {
        return Vec::new();
    }
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = conn.busy_timeout(Duration::from_millis(800));

    let Ok(mut stmt) = conn.prepare(
        "SELECT message_id, author, item_type, created_at, message_json \
         FROM projection_thread_messages \
         WHERE thread_id = ?1 \
         ORDER BY ordinal DESC LIMIT ?2",
    ) else {
        return Vec::new();
    };
    let fetch_lim = (limit.max(10) * 4) as i64;
    let mut out = Vec::new();
    if let Ok(rows) = stmt.query_map((thread_id, fetch_lim), |row| {
        let mid: String = row.get(0)?;
        let author: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        let item_type: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        let created_at: String = row.get::<_, Option<String>>(3)?.unwrap_or_default();
        let raw: String = row.get::<_, Option<String>>(4)?.unwrap_or_default();
        Ok((mid, author, item_type, created_at, raw))
    }) {
        for (mid, author, item_type, created_at, raw) in rows.flatten() {
            if matches!(
                item_type.as_str(),
                "agent_welcome" | "commentary" | "reasoning" | "tool_call" | "tool_result"
            ) {
                continue;
            }
            let parsed: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            let text = parsed
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty()
                || text.starts_with("OpenBot sent this setup message")
            {
                continue;
            }
            let is_user = author.eq_ignore_ascii_case("user");
            out.push(OpenBotChatMessage {
                id: mid,
                is_user,
                sender_id: if is_user {
                    "user".to_string()
                } else {
                    thread_id.to_string()
                },
                sender_name: if is_user {
                    "You".to_string()
                } else {
                    agent_name.to_string()
                },
                text,
                created_at,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out.reverse();
    out
}

pub fn read_openbot_agent_messages(
    thread_id: &str,
    agent_name: &str,
    limit: usize,
) -> Vec<OpenBotChatMessage> {
    let Some(path) = openbot_db_path() else {
        return Vec::new();
    };
    read_openbot_agent_messages_from_path(&path, thread_id, agent_name, limit)
}

/// Reads recent visible messages from an OpenBot channel (group chat with multiple bots, read-only).
pub fn read_openbot_channel_messages_from_path(
    db_path: &Path,
    channel_id: &str,
    limit: usize,
) -> Vec<OpenBotChatMessage> {
    if channel_id.trim().is_empty() {
        return Vec::new();
    }
    let Ok(conn) = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let _ = conn.busy_timeout(Duration::from_millis(800));

    let Ok(mut stmt) = conn.prepare(
        "SELECT message_id, message_json \
         FROM projection_channel_messages \
         WHERE channel_id = ?1 \
         ORDER BY sequence DESC LIMIT ?2",
    ) else {
        return Vec::new();
    };
    let fetch_lim = (limit.max(10) * 5) as i64;
    let mut out = Vec::new();
    if let Ok(rows) = stmt.query_map((channel_id, fetch_lim), |row| {
        let mid: String = row.get(0)?;
        let raw: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
        Ok((mid, raw))
    }) {
        for (mid, raw) in rows.flatten() {
            let parsed: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
            if parsed.get("superseded").and_then(|v| v.as_bool()) == Some(true) {
                continue;
            }
            let author_obj = parsed.get("author");
            let author_kind = author_obj
                .and_then(|a| a.get("kind"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let author_id = author_obj
                .and_then(|a| a.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let author_name = author_obj
                .and_then(|a| a.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("Bot")
                .trim()
                .to_string();
            let is_user = author_kind.eq_ignore_ascii_case("member")
                || author_kind.eq_ignore_ascii_case("user");

            let inner = parsed.get("message").unwrap_or(&parsed);
            let item_type = inner
                .get("itemType")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !is_user
                && !item_type.is_empty()
                && item_type != "final_answer"
                && item_type != "message"
            {
                continue;
            }
            let text = inner
                .get("text")
                .or_else(|| parsed.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                continue;
            }
            let created_at = inner
                .get("createdAt")
                .or_else(|| parsed.get("createdAt"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            out.push(OpenBotChatMessage {
                id: mid,
                is_user,
                sender_id: author_id,
                sender_name: if is_user {
                    "You".to_string()
                } else {
                    author_name
                },
                text,
                created_at,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out.reverse();
    out
}

pub fn read_openbot_channel_messages(
    channel_id: &str,
    limit: usize,
) -> Vec<OpenBotChatMessage> {
    let Some(path) = openbot_db_path() else {
        return Vec::new();
    };
    read_openbot_channel_messages_from_path(&path, channel_id, limit)
}

/// Builds a copy-ready OpenBot HTTP MCP server configuration snippet for 2-way OpenBot -> SelaBar access.
pub fn build_openbot_mcp_setup_guide(port: u16, secret: &str) -> String {
    let p = if port < 1024 { 19480 } else { port };
    let sec = if secret.trim().is_empty() {
        "<BRIDGE_SECRET>"
    } else {
        secret.trim()
    };
    format!(
        "Konfigurasi MCP SelaBar untuk OpenBot (2-Arah):\n\
         - Name: SelaBar\n\
         - Transport: HTTP (Streamable HTTP)\n\
         - URL: http://127.0.0.1:{p}/mcp\n\
         - Header: Authorization: Bearer {sec}\n\n\
         JSON config (untuk MCP client / OpenBot):\n\
         {{\n\
           \"mcpServers\": {{\n\
             \"selabar\": {{\n\
               \"url\": \"http://127.0.0.1:{p}/mcp\",\n\
               \"headers\": {{\n\
                 \"Authorization\": \"Bearer {sec}\"\n\
               }}\n\
             }}\n\
           }}\n\
         }}\n\n\
         Tool yang tersedia otomatis untuk OpenBot:\n\
         selabar_get_schedule, selabar_add_schedule, selabar_get_todos, selabar_add_todo, selabar_toggle_todo, selabar_get_notifs, selabar_notify, selabar_speak, selabar_status, selabar_ask"
    )
}

pub async fn probe_openbot(store: &StoreManager) -> OpenBotProbeInfo {
    let (url, token) = resolve_openbot_connection(store);
    let is_local = is_loopback_url(&url);
    let ws = read_openbot_workspace();

    let client = match integration_http_client(is_local, 5) {
        Ok(c) => c,
        Err(e) => {
            return OpenBotProbeInfo {
                ok: false,
                resolved_url: url,
                agents: ws.agents.into_iter().map(|a| (a.id, a.name)).collect(),
                default_agent_id: String::new(),
                message: format!("HTTP client error: {e}"),
            };
        }
    };

    let endpoint = format!("{}/v1/agents", url.trim_end_matches('/'));
    let mut req = client.get(&endpoint);
    if !token.is_empty() {
        req = req.bearer_auth(&token);
    }

    match req.send().await {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                let msg = if status.as_u16() == 401 {
                    "Token OpenBot ditolak (401). Cek token atau jalankan automation OpenBot."
                        .to_string()
                } else {
                    format!("OpenBot HTTP {}", status.as_u16())
                };
                return OpenBotProbeInfo {
                    ok: false,
                    resolved_url: url,
                    agents: ws.agents.into_iter().map(|a| (a.id, a.name)).collect(),
                    default_agent_id: String::new(),
                    message: msg,
                };
            }
            let val: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let mut agents = parse_openbot_agents_json(&val);
            if agents.is_empty() {
                agents = ws.agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
            }
            let default_agent_id = agents
                .first()
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
            let ch_note = if ws.channels.is_empty() {
                String::new()
            } else {
                format!(" • {} channel", ws.channels.len())
            };
            let message = if agents.is_empty() {
                format!("Terhubung ke {} (belum ada agent aktif)", url)
            } else {
                format!(
                    "Terhubung ke OpenBot ({}) • {} bot{} siap",
                    url,
                    agents.len(),
                    ch_note
                )
            };
            OpenBotProbeInfo {
                ok: true,
                resolved_url: url,
                agents,
                default_agent_id,
                message,
            }
        }
        Err(_) => {
            let local_agents: Vec<(String, String)> =
                ws.agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
            let default_agent_id = local_agents
                .first()
                .map(|(id, _)| id.clone())
                .unwrap_or_default();
            let message = if !local_agents.is_empty() {
                format!(
                    "Terdeteksi {} bot & {} channel lokal OpenBot, tapi OpenBot Automation Server sedang offline. Aktifkan OpenBot Desktop.",
                    local_agents.len(),
                    ws.channels.len()
                )
            } else {
                "OpenBot offline / automation server belum aktif. Buka OpenBot Desktop atau cek URL & Token.".to_string()
            };
            OpenBotProbeInfo {
                ok: false,
                resolved_url: url,
                agents: local_agents,
                default_agent_id,
                message,
            }
        }
    }
}

pub async fn run_openbot_task_for_agent(
    store: &StoreManager,
    agent_id_override: Option<&str>,
    prompt: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<String, String> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        return Err("Dibatalkan".to_string());
    }
    let s = store.get_settings();
    let (url, token) = resolve_openbot_connection(store);
    let base = url.trim_end_matches('/').to_string();
    let is_local = is_loopback_url(&base);
    let client = integration_http_client(is_local, 25)?;

    let mut agent_ref = agent_id_override
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| s.openbot_agent_id.trim().to_string());
    if agent_ref.is_empty() {
        let probe = probe_openbot(store).await;
        if !probe.ok || probe.default_agent_id.is_empty() {
            return Err(probe.message);
        }
        agent_ref = probe.default_agent_id;
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let post_url = format!("{}/v1/agents/{}/messages", base, percent_encode_seg(&agent_ref));
    let mut req = client.post(&post_url).json(&json!({
        "text": prompt,
        "clientMessageId": format!("selabar-{}-{}", percent_encode_seg(&agent_ref), ts),
    }));
    if !token.is_empty() {
        req = req.bearer_auth(&token);
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format!("Gagal menghubungi OpenBot: {e}"))?;
    let status = resp.status();
    let body_txt = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("OpenBot HTTP {}: {}", status.as_u16(), body_txt));
    }

    let receipt: Value =
        serde_json::from_str(&body_txt).map_err(|e| format!("Respon OpenBot invalid: {e}"))?;
    let delivery_id = receipt
        .get("deliveries")
        .and_then(|d| d.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|item| {
                    item.get("recipientAgentId").and_then(|x| x.as_str())
                        == Some(agent_ref.as_str())
                })
                .or_else(|| arr.first())
        })
        .and_then(|item| item.get("id").and_then(|x| x.as_str()))
        .map(|s| s.to_string())
        .ok_or_else(|| "OpenBot tidak mengembalikan delivery ID.".to_string())?;

    let poll_url = format!(
        "{}/v1/agents/{}/deliveries/{}",
        base,
        percent_encode_seg(&agent_ref),
        percent_encode_seg(&delivery_id)
    );
    let started = Instant::now();
    loop {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Dibatalkan".to_string());
        }
        if started.elapsed() >= Duration::from_secs(90) {
            return Err("OpenBot timeout menunggu balasan agent.".to_string());
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Dibatalkan".to_string());
        }

        let mut poll_req = client.get(&poll_url);
        if !token.is_empty() {
            poll_req = poll_req.bearer_auth(&token);
        }
        let Ok(poll_resp) = poll_req.send().await else {
            continue;
        };
        if !poll_resp.status().is_success() {
            continue;
        }
        let Ok(raw) = poll_resp.text().await else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let (st, answer, err) = parse_openbot_delivery_json(&val);
        match st.as_str() {
            "completed" => {
                return Ok(answer.unwrap_or_else(|| "Selesai dijalankan oleh OpenBot.".to_string()));
            }
            "failed" | "interrupted" | "cancelled" => {
                return Err(err
                    .or(answer)
                    .unwrap_or_else(|| format!("OpenBot delivery {st}")));
            }
            _ => {}
        }
    }
}

pub async fn run_openbot_task(
    store: &StoreManager,
    prompt: &str,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<String, String> {
    run_openbot_task_for_agent(store, None, prompt, cancel).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openbot_agents_and_delivery_states() {
        let agents_val = json!([
            { "id": "agent-main", "name": "Sela Assistant" },
            { "id": "agent-code", "name": "Coder" }
        ]);
        let agents = parse_openbot_agents_json(&agents_val);
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0], ("agent-main".to_string(), "Sela Assistant".to_string()));

        let wrapped = json!({ "agents": [{ "id": "a1", "name": "One" }] });
        assert_eq!(parse_openbot_agents_json(&wrapped).len(), 1);

        let done = json!({
            "id": "deliv-1",
            "status": "completed",
            "answer": "Sudah dicek di OpenBot."
        });
        assert_eq!(
            parse_openbot_delivery_json(&done),
            (
                "completed".to_string(),
                Some("Sudah dicek di OpenBot.".to_string()),
                None
            )
        );
    }

    #[test]
    fn reads_openbot_agents_channels_and_messages_from_sqlite() {
        let dir = std::env::temp_dir().join(format!("selabar-ob-db-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("openbot.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE projection_agents (agent_id TEXT PRIMARY KEY, thread_id TEXT, model TEXT, updated_at TEXT, sort_order INTEGER, agent_json TEXT);
                 CREATE TABLE projection_channels (channel_id TEXT PRIMARY KEY, channel_json TEXT);
                 CREATE TABLE projection_channel_messages (channel_id TEXT, message_id TEXT, sequence INTEGER, message_json TEXT);
                 CREATE TABLE projection_thread_messages (thread_id TEXT, message_id TEXT, author TEXT, item_type TEXT, created_at TEXT, ordinal INTEGER, message_json TEXT);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_agents VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (
                    "agent-1",
                    "thread-1",
                    "gemini-4-hydrogen",
                    "2026-12-05T11:00:00Z",
                    0,
                    r#"{"id":"agent-1","name":"ujangkeju","description":"asisten kuliah"}"#,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_channels VALUES (?1, ?2)",
                (
                    "ch-1",
                    r#"{"id":"ch-1","name":"gelo dikit","leadAgentId":"agent-1","members":[{"agentId":"agent-1"}]}"#,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_channel_messages VALUES (?1, ?2, ?3, ?4)",
                (
                    "ch-1",
                    "m-1",
                    1,
                    r#"{"author":{"kind":"member","id":"u1","name":"You"},"superseded":false,"message":{"text":"geloo semuanya","createdAt":"2026-12-05T11:30:00Z"}}"#,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_channel_messages VALUES (?1, ?2, ?3, ?4)",
                (
                    "ch-1",
                    "m-2",
                    2,
                    r#"{"author":{"kind":"agent","id":"agent-1","name":"ujangkeju"},"superseded":false,"message":{"text":"hidden thought","itemType":"commentary"}}"#,
                ),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_channel_messages VALUES (?1, ?2, ?3, ?4)",
                (
                    "ch-1",
                    "m-3",
                    3,
                    r#"{"author":{"kind":"agent","id":"agent-1","name":"ujangkeju"},"superseded":false,"message":{"text":"Gelo juga!","itemType":"final_answer","createdAt":"2026-12-05T11:30:05Z"}}"#,
                ),
            )
            .unwrap();
        }

        let snap = read_openbot_workspace_from_path(&db_path);
        assert_eq!(snap.agents.len(), 1);
        assert_eq!(snap.agents[0].name, "ujangkeju");
        assert_eq!(snap.channels.len(), 1);
        assert_eq!(snap.channels[0].name, "gelo dikit");

        let ch_msgs = read_openbot_channel_messages_from_path(&db_path, "ch-1", 20);
        assert_eq!(ch_msgs.len(), 2);
        assert!(ch_msgs[0].is_user);
        assert_eq!(ch_msgs[0].text, "geloo semuanya");
        assert!(!ch_msgs[1].is_user);
        assert_eq!(ch_msgs[1].sender_name, "ujangkeju");
        assert_eq!(ch_msgs[1].text, "Gelo juga!");

        let guide = build_openbot_mcp_setup_guide(19480, "sec123");
        assert!(guide.contains("http://127.0.0.1:19480/mcp"));
        assert!(guide.contains("selabar_get_schedule"));

        // Exact Bloub colors for user's real seeds (ujangkeju & New agent)
        assert_eq!(resolve_openbot_avatar_hex("first-bot:face:21", None, None), "#8b5cf6");
        assert_eq!(resolve_openbot_avatar_hex("first-bot:face:67", None, None), "#e8483f");

        // MCP registration detection from projection_mcp_servers
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "CREATE TABLE projection_mcp_servers (server_id TEXT PRIMARY KEY, name TEXT, transport TEXT, enabled INTEGER, url TEXT);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO projection_mcp_servers VALUES ('mcp-1', 'selabar', 'http', 1, 'http://127.0.0.1:19480/mcp')",
                [],
            )
            .unwrap();
        }
        assert!(read_openbot_mcp_connected_from_path(&db_path, 19480));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

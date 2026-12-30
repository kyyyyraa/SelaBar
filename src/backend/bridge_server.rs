use crate::backend::BackendServices;
use crate::events::UiEvent;
use serde_json::{json, Value};
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MAX_REQUEST_BYTES: usize = 512 * 1024;

#[derive(Default)]
struct BridgeRuntimeState {
    running: bool,
    port: u16,
    status_msg: String,
    abort_handle: Option<tokio::task::AbortHandle>,
}

pub struct BridgeServerController {
    state: Mutex<BridgeRuntimeState>,
}

impl Default for BridgeServerController {
    fn default() -> Self {
        Self::new()
    }
}

pub fn generate_bridge_secret() -> String {
    let mut out = String::with_capacity(32);
    for idx in 0..4u64 {
        let st = RandomState::new();
        let mut h = st.build_hasher();
        h.write_u64(idx);
        out.push_str(&format!("{:08x}", (h.finish() & 0xFFFF_FFFF) as u32));
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

impl BridgeServerController {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(BridgeRuntimeState {
                running: false,
                port: 0,
                status_msg: "Nonaktif".to_string(),
                abort_handle: None,
            }),
        }
    }

    pub fn status_text(&self) -> String {
        self.state
            .lock()
            .map(|g| g.status_msg.clone())
            .unwrap_or_else(|_| "Status tidak tersedia".to_string())
    }

    pub fn is_running(&self) -> bool {
        self.state.lock().map(|g| g.running).unwrap_or(false)
    }

    /// Starts, stops, or restarts the local HTTP/MCP/Webhook bridge according to current settings.
    pub fn sync(&self, svc: &BackendServices) {
        let s = svc.store.get_settings();
        if !s.bridge_server_enabled {
            if let Ok(mut g) = self.state.lock() {
                if let Some(h) = g.abort_handle.take() {
                    h.abort();
                }
                g.running = false;
                g.port = 0;
                g.status_msg = "Nonaktif".to_string();
            }
            return;
        }

        let desired_port = if s.bridge_server_port < 1024 {
            19480
        } else {
            s.bridge_server_port
        };

        if svc.store.read_bridge_secret(None).trim().is_empty() {
            let generated = generate_bridge_secret();
            let _ = svc.store.write_bridge_secret(Some(&svc.ui), &generated);
        }

        {
            let Ok(mut g) = self.state.lock() else {
                return;
            };
            if g.running && g.port == desired_port && g.abort_handle.is_some() {
                return;
            }
            if let Some(h) = g.abort_handle.take() {
                h.abort();
            }
            g.running = true;
            g.port = desired_port;
            g.status_msg = format!("Memulai bridge di http://127.0.0.1:{}...", desired_port);
        }

        let svc_c = svc.clone();
        let rt_c = svc.rt.clone();
        let handle = rt_c.spawn(async move {
            let addr = format!("127.0.0.1:{}", desired_port);
            match TcpListener::bind(&addr).await {
                Ok(listener) => {
                    if let Ok(mut g) = svc_c.bridge.state.lock() {
                        if g.port == desired_port {
                            g.running = true;
                            g.status_msg = format!(
                                "Aktif di http://127.0.0.1:{} (/mcp • /webhook • /openapi.json)",
                                desired_port
                            );
                        }
                    }
                    svc_c.ui.send(UiEvent::RequestRedraw);
                    serve_loop(listener, svc_c).await;
                }
                Err(e) => {
                    if let Ok(mut g) = svc_c.bridge.state.lock() {
                        g.running = false;
                        g.status_msg = format!("Gagal bind port {}: {}", desired_port, e);
                    }
                    svc_c.ui.send(UiEvent::RequestRedraw);
                }
            }
        });

        if let Ok(mut g) = self.state.lock() {
            if g.running && g.port == desired_port {
                g.abort_handle = Some(handle.abort_handle());
            } else {
                handle.abort();
            }
        }
    }
}

pub(crate) async fn serve_loop(listener: TcpListener, svc: BackendServices) {
    loop {
        // One failed accept must not end the bridge while Settings still shows it as running.
        let Ok((stream, _peer)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        let svc_c = svc.clone();
        tokio::spawn(async move {
            handle_connection(stream, svc_c).await;
        });
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl ParsedHttpRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn query_param(&self, name: &str) -> Option<String> {
        for pair in self.query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k.eq_ignore_ascii_case(name) {
                    return Some(v.trim().to_string());
                }
            }
        }
        None
    }
}

async fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, u16> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    let sep_len;

    loop {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp))
            .await
            .map_err(|_| 408u16)?
            .map_err(|_| 400u16)?;
        if n == 0 {
            return Err(400);
        }
        buf.extend_from_slice(&tmp[..n]);
        if buf.len() > 32 * 1024 {
            return Err(431);
        }
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos;
            sep_len = 4;
            break;
        }
        if let Some(pos) = buf.windows(2).position(|w| w == b"\n\n") {
            header_end = pos;
            sep_len = 2;
            break;
        }
    }

    let head_str = std::str::from_utf8(&buf[..header_end]).map_err(|_| 400u16)?;
    let mut lines = head_str.lines();
    let req_line = lines.next().ok_or(400u16)?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().ok_or(400u16)?.to_ascii_uppercase();
    let raw_target = parts.next().ok_or(400u16)?;
    let no_frag = raw_target.split('#').next().unwrap_or("/");
    let (path, query) = match no_frag.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (no_frag.to_string(), String::new()),
    };

    let mut headers = Vec::new();
    let mut content_len: usize = 0;
    for line in lines {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("content-length") {
                content_len = val.parse::<usize>().map_err(|_| 400u16)?;
                if content_len > MAX_REQUEST_BYTES {
                    return Err(413);
                }
            }
            headers.push((key, val));
        }
    }

    let body_start = header_end + sep_len;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_len {
        let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut tmp))
            .await
            .map_err(|_| 408u16)?
            .map_err(|_| 400u16)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_REQUEST_BYTES {
            return Err(413);
        }
    }
    body.truncate(content_len);

    Ok(ParsedHttpRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

async fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, X-SelaBar-Secret, Mcp-Session-Id\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nConnection: close\r\n\r\n",
        status,
        reason,
        content_type,
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    if !body.is_empty() {
        let _ = stream.write_all(body).await;
    }
    let _ = stream.flush().await;
}

async fn write_json(stream: &mut TcpStream, status: u16, val: Value) {
    let bytes = serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec());
    write_http_response(stream, status, "application/json; charset=utf-8", &bytes).await;
}

fn check_auth(req: &ParsedHttpRequest, expected_secret: &str) -> bool {
    let exp = expected_secret.trim();
    if exp.is_empty() {
        return false;
    }
    if let Some(auth) = req.header("authorization") {
        let trimmed = auth.trim();
        let token = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .map(|s| s.trim())
            .unwrap_or("");
        if constant_time_eq(token.as_bytes(), exp.as_bytes()) {
            return true;
        }
    }
    if let Some(xsec) = req.header("x-selabar-secret") {
        if constant_time_eq(xsec.trim().as_bytes(), exp.as_bytes()) {
            return true;
        }
    }
    if let Some(qtok) = req.query_param("token") {
        if constant_time_eq(qtok.as_bytes(), exp.as_bytes()) {
            return true;
        }
    }
    false
}

fn build_openapi_spec() -> Value {
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "SelaBar Local Bridge API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Bridge dua arah untuk mengirim notifikasi, ucapan TTS, status, atau prompt AI ke SelaBar desktop, serta endpoint MCP Streamable HTTP di /mcp."
        },
        "components": {
            "securitySchemes": {
                "bearerAuth": {
                    "type": "http",
                    "scheme": "bearer"
                }
            }
        },
        "security": [{ "bearerAuth": [] }],
        "paths": {
            "/health": {
                "get": {
                    "summary": "Health check SelaBar bridge",
                    "security": [],
                    "responses": { "200": { "description": "Bridge aktif" } }
                }
            },
            "/webhook": {
                "post": {
                    "summary": "Kirim aksi ke SelaBar (ping, status, get_schedule, add_schedule, get_todos, add_todo, toggle_todo, get_notifs, notify, speak, reply, ask)",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": {
                                    "type": "object",
                                    "properties": {
                                        "action": {
                                            "type": "string",
                                            "enum": [
                                                "ping", "status",
                                                "get_schedule", "add_schedule",
                                                "get_todos", "add_todo", "toggle_todo",
                                                "get_notifs",
                                                "notify", "speak", "reply", "ask"
                                            ]
                                        },
                                        "title": { "type": "string" },
                                        "body": { "type": "string" },
                                        "text": { "type": "string" },
                                        "start": { "type": "string" },
                                        "note": { "type": "string" },
                                        "prompt": { "type": "string" },
                                        "speak": { "type": "boolean" }
                                    },
                                    "required": ["action"]
                                }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Berhasil dijalankan" },
                        "401": { "description": "Bearer secret tidak valid" }
                    }
                }
            },
            "/mcp": {
                "post": {
                    "summary": "MCP Streamable HTTP JSON-RPC 2.0 endpoint",
                    "responses": {
                        "200": { "description": "JSON-RPC response" },
                        "401": { "description": "Bearer secret tidak valid" }
                    }
                }
            }
        }
    })
}

async fn handle_connection(mut stream: TcpStream, svc: BackendServices) {
    let req = match read_http_request(&mut stream).await {
        Ok(r) => r,
        Err(code) => {
            write_json(&mut stream, code, json!({ "ok": false, "error": "Invalid HTTP request" }))
                .await;
            return;
        }
    };

    if req.method == "OPTIONS" {
        write_http_response(&mut stream, 204, "text/plain", b"").await;
        return;
    }

    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => {
            write_json(
                &mut stream,
                200,
                json!({
                    "ok": true,
                    "app": "SelaBar",
                    "version": env!("CARGO_PKG_VERSION"),
                    "mcp": true,
                    "webhook": true,
                    "openapi": "/openapi.json"
                }),
            )
            .await;
        }
        ("GET", "/openapi.json") => {
            write_json(&mut stream, 200, build_openapi_spec()).await;
        }
        ("POST", "/webhook") => {
            let secret = svc.store.read_bridge_secret(None);
            if !check_auth(&req, &secret) {
                write_json(&mut stream, 401, json!({ "ok": false, "error": "Unauthorized" })).await;
                return;
            }
            let payload: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(_) => {
                    write_json(&mut stream, 400, json!({ "ok": false, "error": "Invalid JSON body" })).await;
                    return;
                }
            };
            let (status, resp_val) = execute_webhook_action(&svc, &payload).await;
            write_json(&mut stream, status, resp_val).await;
        }
        ("POST", "/mcp") => {
            let secret = svc.store.read_bridge_secret(None);
            if !check_auth(&req, &secret) {
                write_json(&mut stream, 401, json!({ "ok": false, "error": "Unauthorized" })).await;
                return;
            }
            let rpc: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(_) => {
                    write_json(
                        &mut stream,
                        400,
                        json!({
                            "jsonrpc": "2.0",
                            "id": Value::Null,
                            "error": { "code": -32700, "message": "Parse error" }
                        }),
                    )
                    .await;
                    return;
                }
            };
            let (status, resp_opt) = handle_mcp_rpc(&svc, &rpc).await;
            if let Some(resp_val) = resp_opt {
                write_json(&mut stream, status, resp_val).await;
            } else {
                write_http_response(&mut stream, status, "application/json", b"").await;
            }
        }
        _ => {
            write_json(&mut stream, 404, json!({ "ok": false, "error": "Not found" })).await;
        }
    }
}

async fn execute_webhook_action(svc: &BackendServices, payload: &Value) -> (u16, Value) {
    let action = payload
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("notify")
        .trim()
        .to_ascii_lowercase();

    match action.as_str() {
        "ping" => (200, json!({ "ok": true, "pong": true })),
        "status" => {
            let s = svc.store.get_settings();
            (
                200,
                json!({
                    "ok": true,
                    "app": "SelaBar",
                    "version": env!("CARGO_PKG_VERSION"),
                    "voice_enabled": s.dn_voice_enabled,
                    "tts_voice": s.tts_voice,
                    "shell_mode": s.shell_mode,
                    "bridge_status": svc.bridge.status_text(),
                }),
            )
        }
        "notify" => {
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("SelaBar Bridge")
                .trim()
                .to_string();
            let body = payload
                .get("body")
                .or_else(|| payload.get("text"))
                .or_else(|| payload.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if body.is_empty() {
                return (400, json!({ "ok": false, "error": "body/text wajib diisi" }));
            }
            svc.ui.send(UiEvent::ConvoAiDoneNotification { title, body });
            (200, json!({ "ok": true }))
        }
        "get_schedule" => {
            let events: Vec<crate::state::CalendarEvent> =
                serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
            let reminders: Vec<crate::state::ReminderItem> =
                serde_json::from_value(svc.store.get("reminders")).unwrap_or_default();
            let todos: Vec<crate::state::TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let date_filter = payload
                .get("date")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let filtered_events: Vec<&crate::state::CalendarEvent> = events
                .iter()
                .filter(|e| date_filter.is_empty() || e.date == date_filter)
                .collect();
            let open_todos: Vec<&crate::state::TodoItem> =
                todos.iter().filter(|t| !t.done).collect();

            let mut lines = Vec::new();
            if filtered_events.is_empty() {
                lines.push("Jadwal kalender: kosong.".to_string());
            } else {
                lines.push(format!("Jadwal kalender ({}):", filtered_events.len()));
                for e in &filtered_events {
                    let note_part = if e.note.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", e.note.trim())
                    };
                    lines.push(format!("- {} {} • {}{}", e.date, e.time, e.title, note_part));
                }
            }
            if !reminders.is_empty() {
                lines.push(format!("Pengingat ({}):", reminders.len()));
                for r in &reminders {
                    lines.push(format!("- {}", r.message));
                }
            }
            if !open_todos.is_empty() {
                lines.push(format!("Tugas aktif ({}):", open_todos.len()));
                for t in &open_todos {
                    lines.push(format!("- [ ] {}", t.label));
                }
            }
            (
                200,
                json!({
                    "ok": true,
                    "reply": lines.join("\n"),
                    "calendarEvents": filtered_events,
                    "reminders": reminders,
                    "todos": todos,
                }),
            )
        }
        "add_schedule" => {
            let title = payload
                .get("title")
                .or_else(|| payload.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                return (400, json!({ "ok": false, "error": "title wajib diisi" }));
            }
            let start = payload
                .get("start")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let note = payload
                .get("note")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let (date, time, at_ms) = if let Ok(naive) =
                chrono::NaiveDateTime::parse_from_str(&start, "%Y-%m-%dT%H:%M")
            {
                let dt = chrono::TimeZone::from_local_datetime(&chrono::Local, &naive)
                    .single()
                    .unwrap_or_else(chrono::Local::now);
                (
                    dt.format("%Y-%m-%d").to_string(),
                    dt.format("%H:%M").to_string(),
                    dt.timestamp_millis(),
                )
            } else {
                let now = chrono::Local::now();
                let date = payload
                    .get("date")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| now.format("%Y-%m-%d").to_string());
                let time = payload
                    .get("time")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|| now.format("%H:%M").to_string());
                (date, time, now.timestamp_millis())
            };
            let mut events: Vec<crate::state::CalendarEvent> =
                serde_json::from_value(svc.store.get("calendarEvents")).unwrap_or_default();
            let ev = crate::state::CalendarEvent {
                id: format!("ev-mcp-{}", crate::state::now_unix_ms()),
                title: title.clone(),
                at: at_ms,
                date: date.clone(),
                time: time.clone(),
                end_time: String::new(),
                end_at: 0,
                note,
                ..Default::default()
            };
            events.push(ev.clone());
            if let Ok(v) = serde_json::to_value(&events) {
                svc.store.set(Some(&svc.ui), "calendarEvents", v);
            }
            (
                200,
                json!({
                    "ok": true,
                    "reply": format!("Jadwal '{}' ditambahkan ({} {}).", title, date, time),
                    "event": ev,
                }),
            )
        }
        "get_todos" => {
            let todos: Vec<crate::state::TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let summary = if todos.is_empty() {
                "Daftar tugas SelaBar kosong.".to_string()
            } else {
                todos
                    .iter()
                    .map(|t| format!("- [{}] {}", if t.done { "x" } else { " " }, t.label))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (200, json!({ "ok": true, "reply": summary, "todos": todos }))
        }
        "add_todo" => {
            let label = payload
                .get("label")
                .or_else(|| payload.get("title"))
                .or_else(|| payload.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if label.is_empty() {
                return (400, json!({ "ok": false, "error": "label/title wajib diisi" }));
            }
            let mut todos: Vec<crate::state::TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let item = crate::state::TodoItem {
                id: format!("todo-mcp-{}", crate::state::now_unix_ms()),
                label: label.clone(),
                done: false,
            };
            todos.push(item.clone());
            if let Ok(v) = serde_json::to_value(&todos) {
                svc.store.set(Some(&svc.ui), "todos", v);
            }
            (
                200,
                json!({
                    "ok": true,
                    "reply": format!("Tugas '{}' ditambahkan ke SelaBar.", label),
                    "todo": item,
                }),
            )
        }
        "toggle_todo" => {
            let query = payload
                .get("id")
                .or_else(|| payload.get("label"))
                .or_else(|| payload.get("title"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let mut todos: Vec<crate::state::TodoItem> =
                serde_json::from_value(svc.store.get("todos")).unwrap_or_default();
            let mut matched = None;
            for t in &mut todos {
                if t.id.to_ascii_lowercase() == query
                    || (!query.is_empty() && t.label.to_ascii_lowercase().contains(&query))
                {
                    t.done = !t.done;
                    matched = Some(t.clone());
                    break;
                }
            }
            if let Some(item) = matched {
                if let Ok(v) = serde_json::to_value(&todos) {
                    svc.store.set(Some(&svc.ui), "todos", v);
                }
                (
                    200,
                    json!({
                        "ok": true,
                        "reply": format!("Status tugas '{}' sekarang: {}.", item.label, if item.done { "selesai" } else { "aktif" }),
                        "todo": item,
                    }),
                )
            } else {
                (404, json!({ "ok": false, "error": "Tugas tidak ditemukan di SelaBar" }))
            }
        }
        "get_notifs" => {
            let limit = payload
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(15)
                .clamp(1, 50) as usize;
            let notifs: Vec<crate::state::NotifEntry> =
                serde_json::from_value(svc.store.get("dnNotifList")).unwrap_or_default();
            let slice: Vec<&crate::state::NotifEntry> = notifs.iter().take(limit).collect();
            let summary = if slice.is_empty() {
                "Belum ada notifikasi di SelaBar.".to_string()
            } else {
                slice
                    .iter()
                    .map(|n| format!("- [{}] {}: {}", n.app, n.title, n.body))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (200, json!({ "ok": true, "reply": summary, "notifs": slice }))
        }
        "speak" => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("body"))
                .or_else(|| payload.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                return (400, json!({ "ok": false, "error": "text wajib diisi" }));
            }
            let vm = std::sync::Arc::clone(&svc.voice);
            let spoken = text.clone();
            svc.rt.spawn_blocking(move || {
                let _ = vm.speak(&spoken);
            });
            (200, json!({ "ok": true }))
        }
        "reply" => {
            let title = payload
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("OpenBot")
                .trim()
                .to_string();
            let text = payload
                .get("text")
                .or_else(|| payload.get("body"))
                .or_else(|| payload.get("message"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if text.is_empty() {
                return (400, json!({ "ok": false, "error": "text/body wajib diisi" }));
            }
            crate::logic::router::convo_remember_in_session(
                &svc.store,
                Some(&svc.ui),
                None,
                "assistant",
                &text,
                "openbot-mcp",
                Some(true),
            );
            let preview: String = text.chars().take(180).collect();
            svc.ui.send(UiEvent::ConvoAiDoneNotification {
                title,
                body: preview,
            });
            if payload.get("speak").and_then(|v| v.as_bool()).unwrap_or(false) {
                let vm = std::sync::Arc::clone(&svc.voice);
                svc.rt.spawn_blocking(move || {
                    let _ = vm.speak(&text);
                });
            }
            (200, json!({ "ok": true }))
        }
        "ask" => {
            let prompt = payload
                .get("prompt")
                .or_else(|| payload.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if prompt.is_empty() {
                return (400, json!({ "ok": false, "error": "prompt wajib diisi" }));
            }
            let silent = !payload.get("speak").and_then(|v| v.as_bool()).unwrap_or(false);
            let reply = crate::logic::executor::handle_text_command_direct(svc, &prompt, silent).await;
            (200, json!({ "ok": true, "reply": reply }))
        }
        _ => (
            400,
            json!({ "ok": false, "error": format!("Action '{}' tidak dikenal", action) }),
        ),
    }
}

async fn handle_mcp_rpc(svc: &BackendServices, rpc: &Value) -> (u16, Option<Value>) {
    let id = rpc.get("id").cloned();
    let method = rpc
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if method == "notifications/initialized" || id.is_none() {
        return (202, None);
    }
    let req_id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => (
            200,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "protocolVersion": "2025-03-26",
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "selabar-bridge",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            })),
        ),
        "ping" => (
            200,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {}
            })),
        ),
        "resources/list" => (
            200,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": { "resources": [] }
            })),
        ),
        "tools/list" => (
            200,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "tools": [
                        {
                            "name": "selabar_get_schedule",
                            "description": "Baca daftar jadwal kalender, pengingat, dan tugas (todos) dari SelaBar milik user.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "date": { "type": "string", "description": "Opsional filter tanggal YYYY-MM-DD" }
                                }
                            }
                        },
                        {
                            "name": "selabar_add_schedule",
                            "description": "Tambahkan jadwal/agenda baru ke kalender SelaBar.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "title": { "type": "string" },
                                    "start": { "type": "string", "description": "Waktu mulai format YYYY-MM-DDTHH:MM" },
                                    "note": { "type": "string" }
                                },
                                "required": ["title"]
                            }
                        },
                        {
                            "name": "selabar_get_todos",
                            "description": "Ambil daftar tugas (todos) yang ada di SelaBar.",
                            "inputSchema": { "type": "object", "properties": {} }
                        },
                        {
                            "name": "selabar_add_todo",
                            "description": "Tambahkan tugas baru ke daftar Tugas di SelaBar.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string" }
                                },
                                "required": ["label"]
                            }
                        },
                        {
                            "name": "selabar_toggle_todo",
                            "description": "Tandai tugas SelaBar selesai/belum selesai berdasarkan ID atau kata kunci judul.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "label": { "type": "string" },
                                    "id": { "type": "string" }
                                }
                            }
                        },
                        {
                            "name": "selabar_get_notifs",
                            "description": "Baca daftar notifikasi terbaru yang masuk di SelaBar.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "limit": { "type": "integer" }
                                }
                            }
                        },
                        {
                            "name": "selabar_notify",
                            "description": "Tampilkan notifikasi popup di SelaBar Notch/Island.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "title": { "type": "string" },
                                    "body": { "type": "string" }
                                },
                                "required": ["body"]
                            }
                        },
                        {
                            "name": "selabar_speak",
                            "description": "Ucapkan teks melalui suara TTS SelaBar (Supertonic/Edge/Offline).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "text": { "type": "string" }
                                },
                                "required": ["text"]
                            }
                        },
                        {
                            "name": "selabar_status",
                            "description": "Ambil status aktif SelaBar (versi, voice TTS, mode shell).",
                            "inputSchema": {
                                "type": "object",
                                "properties": {}
                            }
                        },
                        {
                            "name": "selabar_ask",
                            "description": "Jalankan perintah atau pertanyaan lokal lewat AI/executor SelaBar di PC Windows.",
                            "inputSchema": {
                                "type": "object",
                                "properties": {
                                    "prompt": { "type": "string" },
                                    "speak": { "type": "boolean" }
                                },
                                "required": ["prompt"]
                            }
                        }
                    ]
                }
            })),
        ),
        "tools/call" => {
            let params = rpc.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            let mapped_action = match tool_name {
                "selabar_get_schedule" => Some("get_schedule"),
                "selabar_add_schedule" => Some("add_schedule"),
                "selabar_get_todos" => Some("get_todos"),
                "selabar_add_todo" => Some("add_todo"),
                "selabar_toggle_todo" => Some("toggle_todo"),
                "selabar_get_notifs" => Some("get_notifs"),
                "selabar_notify" => Some("notify"),
                "selabar_speak" => Some("speak"),
                "selabar_status" => Some("status"),
                "selabar_ask" => Some("ask"),
                _ => None,
            };
            let Some(act) = mapped_action else {
                return (
                    200,
                    Some(json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "error": { "code": -32601, "message": format!("Unknown tool: {}", tool_name) }
                    })),
                );
            };
            let mut merged = args;
            if let Some(obj) = merged.as_object_mut() {
                obj.insert("action".to_string(), Value::String(act.to_string()));
            }
            let (code, res_val) = execute_webhook_action(svc, &merged).await;
            let text = res_val
                .get("reply")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| res_val.to_string());
            (
                200,
                Some(json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "isError": code >= 400
                    }
                })),
            )
        }
        _ => (
            200,
            Some(json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": { "code": -32601, "message": format!("Method not found: {}", method) }
            })),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::approval_gate::ApprovalGate;
    use crate::backend::click_through::ClickThroughManager;
    use crate::backend::pipe_server::PipeServerManager;
    use crate::backend::store::StoreManager;
    use crate::backend::window_watcher::WindowWatcher;
    use crate::backend::{AskRunController, BackendServices};
    use crate::events::UiSender;
    use crate::voice::VoiceManager;
    use std::sync::Arc;

    #[test]
    fn bridge_secret_and_endpoints_work_end_to_end() {
        let s1 = generate_bridge_secret();
        let s2 = generate_bridge_secret();
        assert_eq!(s1.len(), 32);
        assert_ne!(s1, s2);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let dir = std::env::temp_dir().join(format!("selabar-bridge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = StoreManager::new_in_dir(&dir);
        let _ = store.write_bridge_secret(None, "test-bridge-secret-123");
        let (ui, _rx) = UiSender::pair();
        let bridge = Arc::new(BridgeServerController::new());
        let svc = BackendServices {
            store,
            click_through: ClickThroughManager::new(),
            pipe: PipeServerManager::new(),
            window_watcher: WindowWatcher::new(),
            approval: ApprovalGate::new(),
            ask_ctrl: Arc::new(AskRunController::new()),
            convo_ctrl: Arc::new(AskRunController::new()),
            ocr: None,
            voice: Arc::new(VoiceManager::new()),
            rt: rt.handle().clone(),
            ui,
            bridge: Arc::clone(&bridge),
            phone_share: Arc::new(crate::backend::phone_share::PhoneShareController::new()),
            screen_ring: Arc::new(crate::backend::screen_ring::ScreenRingService::new()),
            dexter: Arc::new(crate::backend::dexter::DexterManager::new()),
            guide_overlay: Arc::new(crate::ui::guide_overlay::GuideOverlayController::new()),
            realtime_live: Arc::new(crate::voice::realtime_live::RealtimeLiveController::new()),
        };

        rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let task = tokio::spawn(serve_loop(listener, svc));

            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let base = format!("http://127.0.0.1:{}", port);

            let health = client.get(format!("{}/health", base)).send().await.unwrap();
            assert_eq!(health.status(), 200);
            let h_json: Value = health.json().await.unwrap();
            assert_eq!(h_json.get("ok").and_then(|v| v.as_bool()), Some(true));
            assert_eq!(h_json.get("mcp").and_then(|v| v.as_bool()), Some(true));

            let spec = client
                .get(format!("{}/openapi.json", base))
                .send()
                .await
                .unwrap();
            assert_eq!(spec.status(), 200);

            let unauth = client
                .post(format!("{}/webhook", base))
                .json(&json!({ "action": "ping" }))
                .send()
                .await
                .unwrap();
            assert_eq!(unauth.status(), 401);

            let ping = client
                .post(format!("{}/webhook", base))
                .bearer_auth("test-bridge-secret-123")
                .json(&json!({ "action": "ping" }))
                .send()
                .await
                .unwrap();
            assert_eq!(ping.status(), 200);
            let ping_j: Value = ping.json().await.unwrap();
            assert_eq!(ping_j.get("pong").and_then(|v| v.as_bool()), Some(true));

            let mcp_init = client
                .post(format!("{}/mcp", base))
                .bearer_auth("test-bridge-secret-123")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
                .send()
                .await
                .unwrap();
            assert_eq!(mcp_init.status(), 200);

            let mcp_list = client
                .post(format!("{}/mcp", base))
                .bearer_auth("test-bridge-secret-123")
                .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
                .send()
                .await
                .unwrap();
            let list_j: Value = mcp_list.json().await.unwrap();
            let tools = list_j["result"]["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 10);

            let add_sched = client
                .post(format!("{}/mcp", base))
                .bearer_auth("test-bridge-secret-123")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 30,
                    "method": "tools/call",
                    "params": {
                        "name": "selabar_add_schedule",
                        "arguments": { "title": "Kuliah Cyber Sosio", "start": "2026-12-10T09:00" }
                    }
                }))
                .send()
                .await
                .unwrap();
            let add_j: Value = add_sched.json().await.unwrap();
            assert_eq!(add_j["result"]["isError"].as_bool(), Some(false));

            let get_sched = client
                .post(format!("{}/mcp?token=test-bridge-secret-123", base))
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 31,
                    "method": "tools/call",
                    "params": { "name": "selabar_get_schedule", "arguments": {} }
                }))
                .send()
                .await
                .unwrap();
            let sched_j: Value = get_sched.json().await.unwrap();
            let sched_txt = sched_j["result"]["content"][0]["text"].as_str().unwrap();
            assert!(sched_txt.contains("Kuliah Cyber Sosio"));

            let mcp_call = client
                .post(format!("{}/mcp", base))
                .bearer_auth("test-bridge-secret-123")
                .json(&json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "tools/call",
                    "params": { "name": "selabar_status", "arguments": {} }
                }))
                .send()
                .await
                .unwrap();
            let call_j: Value = mcp_call.json().await.unwrap();
            assert_eq!(call_j["result"]["isError"].as_bool(), Some(false));

            task.abort();
        });
        let _ = std::fs::remove_dir_all(&dir);
    }
}

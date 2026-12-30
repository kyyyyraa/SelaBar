use crate::backend::store::StoreManager;
use crate::events::{PhonePeerInfo, PhoneShareSnapshot, UiEvent, UiSender};
use qrcode::{EcLevel, QrCode};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SHARE_HTML: &str = include_str!("share_page.html");
const MAX_UPLOAD_BYTES: u64 = 500 * 1024 * 1024;
const IDLE_STOP_SECS: u64 = 15 * 60;
const NAME_MAX_BYTES: usize = 150;

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(hAlgorithm: *mut c_void, pbBuffer: *mut u8, cbBuffer: u32, dwFlags: u32) -> i32;
}

fn fill_random_bytes(buf: &mut [u8]) {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        let mut seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15)
            ^ (std::process::id() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        for b in buf.iter_mut() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            *b = (seed >> 32) as u8;
        }
    }
}

fn random_hex(nbytes: usize) -> String {
    let mut raw = vec![0u8; nbytes];
    fill_random_bytes(&mut raw);
    let mut out = String::with_capacity(nbytes * 2);
    for b in raw {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

fn random_pair_code() -> String {
    let mut raw = [0u8; 4];
    fill_random_bytes(&mut raw);
    let v = u32::from_le_bytes(raw) % 10_000;
    format!("{:04}", v)
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_hidden_bidi_char(c: char) -> bool {
    matches!(
        c,
        '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'
            | '\u{2066}'..='\u{2069}' | '\u{061c}' | '\u{feff}'
    )
}

fn is_windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    let is_port = ["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p).is_some_and(|n| {
            (n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
                || matches!(n, "\u{b9}" | "\u{b2}" | "\u{b3}")
        })
    });
    is_port || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
}

fn clamp_filename_bytes(name: &str) -> String {
    if name.len() <= NAME_MAX_BYTES {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && e.len() <= 16 => (s, Some(e)),
        _ => (name, None),
    };
    let room = NAME_MAX_BYTES.saturating_sub(ext.map_or(0, |e| e.len() + 1));
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut = cut.saturating_sub(1);
    }
    let trimmed_stem = stem[..cut].trim_end();
    match ext {
        Some(e) => format!("{}.{}", trimmed_stem, e),
        None => trimmed_stem.trim_end_matches(['.', ' ']).to_string(),
    }
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let refused = ['<', '>', ':', '"', '|', '?', '*'];
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !is_hidden_bidi_char(*c))
        .map(|c| if refused.contains(&c) { '_' } else { c })
        .collect();
    let stripped = cleaned
        .trim()
        .trim_start_matches('.')
        .trim()
        .trim_end_matches(['.', ' ']);
    let bounded = clamp_filename_bytes(stripped);
    if bounded.is_empty() {
        "File dari HP".to_string()
    } else if is_windows_device_name(&bounded) {
        format!("_{}", bounded)
    } else {
        bounded
    }
}

pub fn numbered_filename(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{} {}.{}", stem, n, ext),
        _ => format!("{} {}", name, n),
    }
}

pub fn publish_unique_file(temp: &Path, dir: &Path, safe_name: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for n in 1..=999 {
        let candidate = dir.join(numbered_filename(safe_name, n));
        if candidate.exists() {
            continue;
        }
        match std::fs::rename(temp, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "terlalu banyak file bernama sama",
    ))
}

pub fn build_qr_matrix(url: &str) -> Result<(usize, Vec<bool>), String> {
    let code = QrCode::with_error_correction_level(url.as_bytes(), EcLevel::M)
        .map_err(|e| format!("QR error: {}", e))?;
    let w = code.width();
    let modules: Vec<bool> = code
        .to_colors()
        .into_iter()
        .map(|c| matches!(c, qrcode::Color::Dark))
        .collect();
    Ok((w, modules))
}

fn is_lan_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !ip.is_loopback()
        && !ip.is_unspecified()
        && (o[0] == 10
            || (o[0] == 172 && (16..=31).contains(&o[1]))
            || (o[0] == 192 && o[1] == 168)
            || (o[0] == 169 && o[1] == 254))
}

pub fn detect_lan_ipv4() -> Result<Ipv4Addr, String> {
    for target in ["192.168.1.1:80", "10.0.0.1:80", "1.1.1.1:80"] {
        if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(SocketAddr::V4(addr)) = sock.local_addr() {
                    let ip = *addr.ip();
                    if is_lan_ipv4(ip) || (!ip.is_loopback() && !ip.is_unspecified()) {
                        return Ok(ip);
                    }
                }
            }
        }
    }
    Err("Tidak menemukan IP Wi-Fi / LAN aktif di laptop".to_string())
}

pub fn receive_folder() -> PathBuf {
    let base = std::env::var("USERPROFILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("Downloads").join("SelaBar").join("Phone")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PeerStatus {
    Asking,
    Allowed,
    Denied,
    Removed,
}

impl PeerStatus {
    fn as_str(&self) -> &'static str {
        match self {
            PeerStatus::Asking => "asking",
            PeerStatus::Allowed => "allowed",
            PeerStatus::Denied => "denied",
            PeerStatus::Removed => "removed",
        }
    }
}

struct PeerRecord {
    id: String,
    secret: String,
    device: String,
    address: String,
    code: String,
    status: PeerStatus,
    uploaded_count: usize,
}

struct SessionInner {
    stop_flag: AtomicBool,
    token: String,
    url: String,
    lan_ip: Ipv4Addr,
    qr_size: usize,
    qr_modules: Vec<bool>,
    receive_dir: PathBuf,
    peers: Mutex<Vec<PeerRecord>>,
    received_total: Mutex<usize>,
    last_activity: Mutex<Instant>,
    store: StoreManager,
    ui: UiSender,
}

impl SessionInner {
    fn touch(&self) {
        if let Ok(mut g) = self.last_activity.lock() {
            *g = Instant::now();
        }
    }

    fn snapshot(&self) -> PhoneShareSnapshot {
        if self.stop_flag.load(Ordering::Relaxed) {
            return PhoneShareSnapshot::default();
        }
        let mut asking = Vec::new();
        let mut connected = Vec::new();
        if let Ok(peers) = self.peers.lock() {
            for p in peers.iter() {
                let info = PhonePeerInfo {
                    id: p.id.clone(),
                    device: p.device.clone(),
                    address: p.address.clone(),
                    code: p.code.clone(),
                    allowed: p.status == PeerStatus::Allowed,
                    uploaded_count: p.uploaded_count,
                };
                match p.status {
                    PeerStatus::Asking => asking.push(info),
                    PeerStatus::Allowed => connected.push(info),
                    PeerStatus::Denied | PeerStatus::Removed => {}
                }
            }
        }
        let received_total = self.received_total.lock().map(|g| *g).unwrap_or(0);
        PhoneShareSnapshot {
            running: true,
            url: self.url.clone(),
            lan_ip: self.lan_ip.to_string(),
            qr_size: self.qr_size,
            qr_modules: self.qr_modules.clone(),
            asking,
            connected,
            received_total,
            error: String::new(),
        }
    }

    fn emit(&self) {
        self.ui.send(UiEvent::PhoneShareUpdated(self.snapshot()));
    }
}

#[derive(Default)]
pub struct PhoneShareController {
    active: Mutex<Option<Arc<SessionInner>>>,
}

impl PhoneShareController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(&self, store: StoreManager, ui: UiSender, rt: &tokio::runtime::Handle) {
        self.stop_internal();
        let lan_ip = match detect_lan_ipv4() {
            Ok(ip) => ip,
            Err(err) => {
                ui.send(UiEvent::PhoneShareUpdated(PhoneShareSnapshot {
                    error: err,
                    ..Default::default()
                }));
                return;
            }
        };

        let store_c = store.clone();
        let ui_c = ui.clone();
        let active_ref = match self.active.lock() {
            Ok(_) => {}
            Err(_) => return,
        };
        let _ = active_ref;

        let token = random_hex(12);
        let receive_dir = receive_folder();
        let ui_err = ui.clone();

        // Bind synchronously using std::net::TcpListener first so UI receives QR immediately
        let mut bound: Option<std::net::TcpListener> = None;
        for port in (48120..=48155).chain(std::iter::once(0)) {
            if let Ok(l) = std::net::TcpListener::bind(SocketAddr::new(IpAddr::V4(lan_ip), port)) {
                let _ = l.set_nonblocking(true);
                bound = Some(l);
                break;
            }
        }
        let Some(std_listener) = bound else {
            ui_err.send(UiEvent::PhoneShareUpdated(PhoneShareSnapshot {
                error: "Gagal membuka port Wi-Fi lokal untuk berbagi file".to_string(),
                ..Default::default()
            }));
            return;
        };
        let Ok(local_addr) = std_listener.local_addr() else {
            return;
        };
        let port = local_addr.port();
        let url = format!("http://{}:{}/s/{}", lan_ip, port, token);
        let (qr_size, qr_modules) = match build_qr_matrix(&url) {
            Ok(m) => m,
            Err(err) => {
                ui_err.send(UiEvent::PhoneShareUpdated(PhoneShareSnapshot {
                    error: err,
                    ..Default::default()
                }));
                return;
            }
        };

        let sess = Arc::new(SessionInner {
            stop_flag: AtomicBool::new(false),
            token,
            url,
            lan_ip,
            qr_size,
            qr_modules,
            receive_dir,
            peers: Mutex::new(Vec::new()),
            received_total: Mutex::new(0),
            last_activity: Mutex::new(Instant::now()),
            store: store_c,
            ui: ui_c,
        });

        if let Ok(mut g) = self.active.lock() {
            *g = Some(Arc::clone(&sess));
        }
        sess.emit();
        crate::backend::logfile::append(&format!("[phone_share] listening on {}:{}", lan_ip, port));

        let sess_srv = Arc::clone(&sess);
        rt.spawn(async move {
            let Ok(listener) = TcpListener::from_std(std_listener) else {
                sess_srv.stop_flag.store(true, Ordering::Relaxed);
                sess_srv.ui.send(UiEvent::PhoneShareUpdated(PhoneShareSnapshot {
                    error: "Gagal menginisialisasi server TCP lokal".to_string(),
                    ..Default::default()
                }));
                return;
            };
            let mut idle_tick = tokio::time::interval(Duration::from_secs(10));
            loop {
                tokio::select! {
                    _ = idle_tick.tick() => {
                        if sess_srv.stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        let expired = sess_srv
                            .last_activity
                            .lock()
                            .map(|t| t.elapsed() >= Duration::from_secs(IDLE_STOP_SECS))
                            .unwrap_or(false);
                        if expired {
                            sess_srv.stop_flag.store(true, Ordering::Relaxed);
                            sess_srv.emit();
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        if sess_srv.stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        if let Ok((stream, addr)) = accept_res {
                            let s = Arc::clone(&sess_srv);
                            tokio::spawn(async move {
                                handle_client(s, stream, addr).await;
                            });
                        }
                    }
                }
            }
        });
    }

    fn stop_internal(&self) {
        if let Ok(mut g) = self.active.lock() {
            if let Some(s) = g.take() {
                s.stop_flag.store(true, Ordering::Relaxed);
            }
        }
    }

    pub fn stop(&self, ui: &UiSender) {
        self.stop_internal();
        ui.send(UiEvent::PhoneShareUpdated(PhoneShareSnapshot::default()));
    }

    pub fn answer_peer(&self, peer_id: &str, allow: bool) {
        let sess = self.active.lock().ok().and_then(|g| g.clone());
        if let Some(s) = sess {
            if let Ok(mut peers) = s.peers.lock() {
                if let Some(p) = peers.iter_mut().find(|p| p.id == peer_id) {
                    p.status = if allow {
                        PeerStatus::Allowed
                    } else {
                        PeerStatus::Denied
                    };
                }
            }
            s.touch();
            s.emit();
        }
    }

    pub fn remove_peer(&self, peer_id: &str) {
        let sess = self.active.lock().ok().and_then(|g| g.clone());
        if let Some(s) = sess {
            if let Ok(mut peers) = s.peers.lock() {
                if let Some(p) = peers.iter_mut().find(|p| p.id == peer_id) {
                    p.status = PeerStatus::Removed;
                }
            }
            s.touch();
            s.emit();
        }
    }
}

pub fn open_firewall_settings() {
    crate::backend::logfile::append("[phone_share] opening Windows Firewall dialog");
    let _ = crate::backend::system::silent(&mut std::process::Command::new("control"))
        .arg("firewall.cpl")
        .spawn();
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query_params(query: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    map
}

fn extract_cookie<'a>(headers: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    let raw = headers.get("cookie")?;
    for part in raw.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            if k.trim() == key {
                return Some(v.trim());
            }
        }
    }
    None
}

async fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) {
    let mut head = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        status,
        content_type,
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{}: {}\r\n", k, v));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
}

fn guess_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" | "json" | "csv" => "text/plain; charset=utf-8",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

fn is_image_ext(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
    )
}

fn list_shelf_files(store: &StoreManager) -> Vec<PathBuf> {
    let arr: Vec<String> = serde_json::from_value(store.get("shelf")).unwrap_or_default();
    arr.into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .collect()
}

fn is_allowed_remote_ip(ip: IpAddr, session_lan: Ipv4Addr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_lan_ipv4(v4) || v4 == session_lan,
        IpAddr::V6(_) => false,
    }
}

async fn handle_client(sess: Arc<SessionInner>, mut stream: TcpStream, peer_addr: SocketAddr) {
    if sess.stop_flag.load(Ordering::Relaxed) {
        return;
    }
    if !is_allowed_remote_ip(peer_addr.ip(), sess.lan_ip) {
        send_response(&mut stream, "403 Forbidden", "text/plain", &[], b"Forbidden").await;
        return;
    }

    let mut buf = Vec::with_capacity(8192);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        if buf.len() > 32 * 1024 {
            send_response(&mut stream, "431 Request Header Fields Too Large", "text/plain", &[], b"Too big").await;
            return;
        }
        match tokio::time::timeout(Duration::from_secs(15), stream.read(&mut tmp)).await {
            Ok(Ok(0)) | Err(_) => return,
            Ok(Ok(n)) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
            }
            Ok(Err(_)) => return,
        }
    }

    let head_str = String::from_utf8_lossy(&buf[..header_end - 4]);
    let mut lines = head_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let query = parse_query_params(query_str);

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // Main HTML portal: /s/<token>
    if method == "GET" {
        if let Some(tok) = path.strip_prefix("/s/") {
            if constant_time_eq(tok.as_bytes(), sess.token.as_bytes()) {
                sess.touch();
                send_response(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    &[],
                    SHARE_HTML.as_bytes(),
                )
                .await;
                return;
            }
        }
    }

    // All /api/* routes require ?token= matching session token
    let supplied_token = query.get("token").map(|s| s.as_str()).unwrap_or("");
    if !constant_time_eq(supplied_token.as_bytes(), sess.token.as_bytes()) {
        send_response(&mut stream, "403 Forbidden", "text/plain", &[], b"Invalid token").await;
        return;
    }

    if method == "POST" && path == "/api/pair" {
        sess.touch();
        let dev_hint = headers
            .get("x-device-name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("Perangkat HP");
        let existing_cookie = extract_cookie(&headers, "selabar_phone").map(str::to_string);
        let addr_ip = peer_addr.ip().to_string();

        let (peer_secret, state_str, code) = {
            let mut peers = sess.peers.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(sec) = existing_cookie {
                if let Some(p) = peers
                    .iter()
                    .find(|p| constant_time_eq(p.secret.as_bytes(), sec.as_bytes()))
                {
                    (p.secret.clone(), p.status.as_str().to_string(), p.code.clone())
                } else {
                    let rec = PeerRecord {
                        id: random_hex(6),
                        secret: random_hex(16),
                        device: dev_hint.chars().take(40).collect(),
                        address: addr_ip,
                        code: random_pair_code(),
                        status: PeerStatus::Asking,
                        uploaded_count: 0,
                    };
                    let out = (rec.secret.clone(), "asking".to_string(), rec.code.clone());
                    peers.push(rec);
                    out
                }
            } else {
                let rec = PeerRecord {
                    id: random_hex(6),
                    secret: random_hex(16),
                    device: dev_hint.chars().take(40).collect(),
                    address: addr_ip,
                    code: random_pair_code(),
                    status: PeerStatus::Asking,
                    uploaded_count: 0,
                };
                let out = (rec.secret.clone(), "asking".to_string(), rec.code.clone());
                peers.push(rec);
                out
            }
        };
        sess.emit();

        let host_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Laptop".to_string());
        let cookie_val = format!("selabar_phone={}; Path=/; HttpOnly; SameSite=Lax", peer_secret);
        let body = json!({
            "state": state_str,
            "code": code,
            "hostName": host_name,
            "files": []
        })
        .to_string();
        send_response(
            &mut stream,
            "200 OK",
            "application/json",
            &[("Set-Cookie", &cookie_val)],
            body.as_bytes(),
        )
        .await;
        return;
    }

    let cookie_secret = extract_cookie(&headers, "selabar_phone").unwrap_or("");
    let peer_status_opt: Option<(String, PeerStatus, String)> = sess
        .peers
        .lock()
        .ok()
        .and_then(|peers| {
            peers
                .iter()
                .find(|p| constant_time_eq(p.secret.as_bytes(), cookie_secret.as_bytes()))
                .map(|p| (p.id.clone(), p.status, p.code.clone()))
        });

    let Some((peer_id, peer_status, peer_code)) = peer_status_opt else {
        send_response(&mut stream, "401 Unauthorized", "text/plain", &[], b"Pair first").await;
        return;
    };

    if method == "GET" && path == "/api/status" {
        let host_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Laptop".to_string());
        let files_json: Vec<Value> = if peer_status == PeerStatus::Allowed {
            list_shelf_files(&sess.store)
                .into_iter()
                .enumerate()
                .map(|(idx, p)| {
                    let name = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("file")
                        .to_string();
                    let ext = p
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_string();
                    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    json!({
                        "idx": idx,
                        "name": name,
                        "ext": ext,
                        "size": size,
                        "isImage": is_image_ext(&p),
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let body = json!({
            "state": peer_status.as_str(),
            "code": peer_code,
            "hostName": host_name,
            "files": files_json,
        })
        .to_string();
        send_response(&mut stream, "200 OK", "application/json", &[], body.as_bytes()).await;
        return;
    }

    if peer_status != PeerStatus::Allowed {
        send_response(&mut stream, "403 Forbidden", "text/plain", &[], b"Not allowed").await;
        return;
    }

    if method == "GET" {
        if let Some(idx_s) = path.strip_prefix("/api/file/") {
            if let Ok(idx) = idx_s.parse::<usize>() {
                let files = list_shelf_files(&sess.store);
                // The list can shift between showing the page and tapping a file.
                let same_name = |p: &PathBuf| {
                    query.get("name").is_none_or(|n| {
                        p.file_name().and_then(|f| f.to_str()).is_some_and(|f| f == n)
                    })
                };
                let wanted = files.get(idx).filter(|p| same_name(p)).or_else(|| files.iter().find(|p| same_name(p)));
                if let Some(fpath) = wanted {
                    if let Ok(mut file) = tokio::fs::File::open(fpath).await {
                        if let Ok(meta) = file.metadata().await {
                            sess.touch();
                            let fname = fpath
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(sanitize_filename)
                                .unwrap_or_else(|| "file".to_string());
                            let inline = query.get("inline").map(|v| v == "1").unwrap_or(false);
                            let disp = if inline {
                                format!("inline; filename=\"{}\"", fname.replace('"', "_"))
                            } else {
                                format!("attachment; filename=\"{}\"", fname.replace('"', "_"))
                            };
                            let head = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Disposition: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
                                guess_mime(fpath),
                                meta.len(),
                                disp
                            );
                            if stream.write_all(head.as_bytes()).await.is_ok() {
                                let mut chunk = [0u8; 64 * 1024];
                                loop {
                                    match file.read(&mut chunk).await {
                                        Ok(0) => break,
                                        Ok(n) => {
                                            if stream.write_all(&chunk[..n]).await.is_err() {
                                                break;
                                            }
                                            sess.touch();
                                        }
                                        Err(_) => break,
                                    }
                                }
                                let _ = stream.flush().await;
                            }
                            return;
                        }
                    }
                }
            }
            send_response(&mut stream, "404 Not Found", "text/plain", &[], b"File not found").await;
            return;
        }
    }

    if method == "POST" && path == "/api/upload" {
        let content_len: u64 = headers
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        if content_len == 0 || content_len > MAX_UPLOAD_BYTES {
            send_response(
                &mut stream,
                "413 Payload Too Large",
                "text/plain",
                &[],
                b"Ukuran file kosong atau melebihi batas 500 MB",
            )
            .await;
            return;
        }
        let raw_name = headers
            .get("x-file-name")
            .map(|s| percent_decode(s))
            .unwrap_or_else(|| "file.bin".to_string());
        let safe_name = sanitize_filename(&raw_name);
        if let Err(e) = std::fs::create_dir_all(&sess.receive_dir) {
            let msg = format!("Gagal membuat folder tujuan: {}", e);
            send_response(&mut stream, "500 Internal Server Error", "text/plain", &[], msg.as_bytes()).await;
            return;
        }
        let part_path = sess.receive_dir.join(format!(".part-{}", random_hex(8)));
        let Ok(mut f) = tokio::fs::File::create(&part_path).await else {
            send_response(&mut stream, "500 Internal Server Error", "text/plain", &[], b"Cannot write").await;
            return;
        };

        let mut received: u64 = 0;
        let initial_body = &buf[header_end..];
        let take_init = (initial_body.len() as u64).min(content_len) as usize;
        if take_init > 0 {
            if f.write_all(&initial_body[..take_init]).await.is_err() {
                let _ = tokio::fs::remove_file(&part_path).await;
                return;
            }
            received += take_init as u64;
        }
        let mut chunk = [0u8; 64 * 1024];
        while received < content_len {
            let need = ((content_len - received) as usize).min(chunk.len());
            match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk[..need])).await {
                Ok(Ok(0)) | Err(_) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return;
                }
                Ok(Ok(n)) => {
                    if f.write_all(&chunk[..n]).await.is_err() {
                        let _ = tokio::fs::remove_file(&part_path).await;
                        return;
                    }
                    received += n as u64;
                    sess.touch();
                }
                Ok(Err(_)) => {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return;
                }
            }
        }
        let _ = f.flush().await;
        drop(f);

        match publish_unique_file(&part_path, &sess.receive_dir, &safe_name) {
            Ok(saved_path) => {
                let saved_str = saved_path.to_string_lossy().to_string();
                let mut cur_shelf: Vec<String> =
                    serde_json::from_value(sess.store.get("shelf")).unwrap_or_default();
                if !cur_shelf.contains(&saved_str) {
                    cur_shelf.insert(0, saved_str.clone());
                    if cur_shelf.len() > 40 {
                        cur_shelf.truncate(40);
                    }
                    if let Ok(v) = serde_json::to_value(cur_shelf) {
                        sess.store.set(Some(&sess.ui), "shelf", v);
                    }
                }
                if let Ok(mut peers) = sess.peers.lock() {
                    if let Some(p) = peers.iter_mut().find(|p| p.id == peer_id) {
                        p.uploaded_count = p.uploaded_count.saturating_add(1);
                    }
                }
                if let Ok(mut tot) = sess.received_total.lock() {
                    *tot = tot.saturating_add(1);
                }
                sess.touch();
                sess.emit();
                let saved_name = saved_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&safe_name)
                    .to_string();
                sess.ui.send(UiEvent::PhoneFileReceived {
                    filename: saved_name,
                    path: saved_str.clone(),
                });
                crate::backend::logfile::append(&format!("[phone_share] received {}", saved_str));
                send_response(&mut stream, "200 OK", "application/json", &[], b"{\"ok\":true}").await;
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                let msg = format!("Gagal menyimpan file: {}", e);
                send_response(&mut stream, "500 Internal Server Error", "text/plain", &[], msg.as_bytes()).await;
            }
        }
        return;
    }

    send_response(&mut stream, "404 Not Found", "text/plain", &[], b"Not Found").await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_blocks_traversal_and_windows_devices() {
        assert_eq!(sanitize_filename("../../Windows/system32/evil.exe"), "evil.exe");
        assert_eq!(sanitize_filename("photo:stream?.png."), "photo_stream_.png");
        assert_eq!(sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(sanitize_filename("nul"), "_nul");
        assert_eq!(sanitize_filename("   ...  "), "File dari HP");
        // BiDi override chars stripped
        assert_eq!(sanitize_filename("doc\u{202e}fdp.exe"), "docfdp.exe");
    }

    #[test]
    fn unique_numbered_path_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("selabar_share_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let t1 = dir.join(".tmp1");
        std::fs::write(&t1, b"a").unwrap();
        let p1 = publish_unique_file(&t1, &dir, "foto.jpg").unwrap();
        assert_eq!(p1.file_name().unwrap().to_str().unwrap(), "foto.jpg");

        let t2 = dir.join(".tmp2");
        std::fs::write(&t2, b"b").unwrap();
        let p2 = publish_unique_file(&t2, &dir, "foto.jpg").unwrap();
        assert_eq!(p2.file_name().unwrap().to_str().unwrap(), "foto 2.jpg");
        assert_eq!(std::fs::read(&p1).unwrap(), b"a");
        assert_eq!(std::fs::read(&p2).unwrap(), b"b");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn qr_code_matrix_generates_square_modules() {
        let (sz, mods) = build_qr_matrix("http://192.168.1.5:48120/s/abcdef").unwrap();
        assert!(sz >= 21);
        assert_eq!(mods.len(), sz * sz);
        assert!(mods.iter().any(|&m| m));
    }

    #[test]
    fn constant_time_eq_compares_bytes_correctly() {
        assert!(constant_time_eq(b"secret123", b"secret123"));
        assert!(!constant_time_eq(b"secret123", b"secret124"));
        assert!(!constant_time_eq(b"short", b"longer"));
    }
}

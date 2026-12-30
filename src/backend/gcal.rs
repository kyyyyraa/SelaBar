use crate::backend::bridge_server::generate_bridge_secret;
use crate::backend::clipboard;
use crate::backend::lrc::urlencode;
use crate::backend::store::StoreManager;
use crate::backend::system;
use crate::events::{UiEvent, UiSender};
use crate::state::{now_unix_ms, CalendarEvent, ReminderItem};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{DateTime, Duration as ChronoDur, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v2/userinfo";
const GCAL_API_BASE: &str = "https://www.googleapis.com/calendar/v3";
const GCAL_SCOPES: &str = "https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/calendar.readonly https://www.googleapis.com/auth/userinfo.email";

fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(18))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

/// Pure-Rust FIPS 180-4 SHA-256 used for OAuth 2.0 PKCE S256 challenges.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn pkce_s256_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(sha256(verifier.as_bytes()))
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query_params(raw_target: &str) -> Vec<(String, String)> {
    let query = raw_target.split_once('?').map(|(_, q)| q).unwrap_or("");
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(part), String::new()),
        })
        .collect()
}

fn oauth_html_page(ok: bool, title: &str, subtitle: &str) -> String {
    let accent = if ok { "#34D399" } else { "#F87171" };
    let icon = if ok { "&#10003;" } else { "!" };
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>SelaBar Google Calendar</title>\
        <style>body{{margin:0;height:100vh;display:flex;align-items:center;justify-content:center;\
        background:#0b0c10;color:#f4f4f5;font-family:-apple-system,Segoe UI,sans-serif;}}\
        .card{{background:#14161c;border:1px solid rgba(255,255,255,.1);border-radius:18px;\
        padding:32px 36px;max-width:420px;text-align:center;box-shadow:0 20px 60px rgba(0,0,0,.5);}}\
        .badge{{width:48px;height:48px;border-radius:50%;margin:0 auto 16px;display:flex;\
        align-items:center;justify-content:center;font-size:22px;font-weight:700;\
        background:rgba(255,255,255,.06);color:{accent};border:1px solid {accent};}}\
        h1{{font-size:18px;margin:0 0 8px;}}p{{font-size:13px;color:rgba(244,244,245,.68);\
        line-height:1.5;margin:0;}}</style></head><body><div class=\"card\">\
        <div class=\"badge\">{icon}</div><h1>{title}</h1><p>{subtitle}</p></div></body></html>"
    )
}

async fn write_http_html(stream: &mut tokio::net::TcpStream, status: &str, html: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    );
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.flush().await;
}

pub async fn start_oauth_flow(
    store: StoreManager,
    ui: UiSender,
    client_id: String,
    client_secret: String,
    auto_open_browser: bool,
    cancel: Arc<AtomicBool>,
) {
    let cid = client_id.trim().to_string();
    let csec = client_secret.trim().to_string();
    if cid.is_empty() {
        ui.send(UiEvent::GcalAuthDone {
            ok: false,
            email: String::new(),
            message: "Client ID Google belum diisi.".to_string(),
        });
        return;
    }

    let mut patch = Map::new();
    patch.insert("gcalClientId".to_string(), Value::String(cid.clone()));
    store.patch_settings(Some(&ui), patch);
    if !csec.is_empty() {
        store.write_gcal_client_secret(Some(&ui), &csec);
    } else {
        store.write_gcal_client_secret(Some(&ui), "");
    }

    let listener = match TcpListener::bind("127.0.0.1:0").await {
        Ok(l) => l,
        Err(e) => {
            ui.send(UiEvent::GcalAuthDone {
                ok: false,
                email: String::new(),
                message: format!("Gagal membuka port OAuth lokal: {e}"),
            });
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    if port == 0 {
        ui.send(UiEvent::GcalAuthDone {
            ok: false,
            email: String::new(),
            message: "Gagal menentukan port OAuth lokal.".to_string(),
        });
        return;
    }

    let redirect_uri = format!("http://127.0.0.1:{}/callback", port);
    let verifier = format!("{}{}", generate_bridge_secret(), generate_bridge_secret());
    let challenge = pkce_s256_challenge(&verifier);
    let expected_state = generate_bridge_secret();

    let auth_query = form_encode(&[
        ("client_id", &cid),
        ("redirect_uri", &redirect_uri),
        ("response_type", "code"),
        ("scope", GCAL_SCOPES),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &expected_state),
    ]);
    let auth_url = format!("{}?{}", GOOGLE_AUTH_URL, auth_query);
    if !auto_open_browser {
        clipboard::copy_text(&auth_url);
    }
    ui.send(UiEvent::GcalAuthLinkReady {
        url: auth_url.clone(),
        auto_opened: auto_open_browser,
    });
    if auto_open_browser {
        system::open_url_async(&auth_url);
    }

    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);

    let code = loop {
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            ui.send(UiEvent::GcalAuthDone {
                ok: false,
                email: String::new(),
                message: "Login Google kedaluwarsa (timeout 3 menit). Coba lagi.".to_string(),
            });
            return;
        }
        let wait_slice = (deadline - now).min(Duration::from_millis(250));
        let Ok(accept_res) = tokio::time::timeout(wait_slice, listener.accept()).await else {
            continue;
        };
        let Ok((mut stream, _)) = accept_res else {
            continue;
        };

        let mut buf = [0u8; 4096];
        let n = match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => n,
            _ => continue,
        };
        let req_txt = String::from_utf8_lossy(&buf[..n]);
        let first_line = req_txt.lines().next().unwrap_or("");
        let target = first_line.split_whitespace().nth(1).unwrap_or("/");
        if target.starts_with("/favicon") {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        }

        let params = parse_query_params(target);
        let err_param = params
            .iter()
            .find(|(k, _)| k == "error")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        if !err_param.is_empty() {
            let html = oauth_html_page(
                false,
                "Login Google Dibatalkan",
                "Kamu bisa menutup tab ini dan kembali ke SelaBar.",
            );
            write_http_html(&mut stream, "400 Bad Request", &html).await;
            ui.send(UiEvent::GcalAuthDone {
                ok: false,
                email: String::new(),
                message: format!("Otorisasi dibatalkan: {err_param}"),
            });
            return;
        }

        let got_state = params
            .iter()
            .find(|(k, _)| k == "state")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        let got_code = params
            .iter()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();

        if got_code.is_empty() || got_state != expected_state {
            let html = oauth_html_page(
                false,
                "State OAuth Tidak Valid",
                "Permintaan login tidak cocok. Silakan ulangi dari SelaBar Settings.",
            );
            write_http_html(&mut stream, "400 Bad Request", &html).await;
            continue;
        }

        let html = oauth_html_page(
            true,
            "Google Calendar Terhubung",
            "Berhasil terhubung ke SelaBar. Kamu bisa menutup tab ini sekarang.",
        );
        write_http_html(&mut stream, "200 OK", &html).await;
        break got_code;
    };

    let mut form_pairs: Vec<(&str, &str)> = vec![
        ("code", &code),
        ("client_id", &cid),
        ("redirect_uri", &redirect_uri),
        ("code_verifier", &verifier),
        ("grant_type", "authorization_code"),
    ];
    if !csec.is_empty() {
        form_pairs.push(("client_secret", &csec));
    }
    let body = form_encode(&form_pairs);

    let token_resp = match http_client()
        .post(GOOGLE_TOKEN_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            ui.send(UiEvent::GcalAuthDone {
                ok: false,
                email: String::new(),
                message: format!("Gagal menukar token Google: {e}"),
            });
            return;
        }
    };

    let status = token_resp.status().as_u16();
    let token_json: Value = token_resp.json().await.unwrap_or(Value::Null);
    if status >= 400 {
        let desc = token_json
            .get("error_description")
            .or_else(|| token_json.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Token exchange ditolak Google");
        ui.send(UiEvent::GcalAuthDone {
            ok: false,
            email: String::new(),
            message: format!("OAuth gagal ({status}): {desc}"),
        });
        return;
    }

    let access_token = token_json
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let refresh_token = token_json
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let expires_in = token_json
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);

    if access_token.is_empty() {
        ui.send(UiEvent::GcalAuthDone {
            ok: false,
            email: String::new(),
            message: "Google tidak mengembalikan access_token.".to_string(),
        });
        return;
    }

    let granted_scope = token_json
        .get("scope")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !granted_scope.is_empty() && !granted_scope.to_ascii_lowercase().contains("calendar") {
        ui.send(UiEvent::GcalAuthDone {
            ok: false,
            email: String::new(),
            message: "Izin Google Calendar belum dicentang saat login Google. Klik Generate & Copy Link ulang lalu centang semua izin Google Calendar.".to_string(),
        });
        return;
    }

    let email = fetch_google_email(&access_token).await.unwrap_or_default();
    store.write_gcal_access_token(Some(&ui), &access_token);
    if !refresh_token.is_empty() {
        store.write_gcal_refresh_token(Some(&ui), &refresh_token);
    }

    let expires_at = Utc::now().timestamp() + expires_in.saturating_sub(60).max(60);
    let mut patch = Map::new();
    patch.insert("gcalEnabled".to_string(), Value::Bool(true));
    patch.insert("gcalNeedsLogin".to_string(), Value::Bool(false));
    patch.insert("gcalTokenExpiresAt".to_string(), json!(expires_at));
    if !email.is_empty() {
        patch.insert("gcalAccountEmail".to_string(), Value::String(email.clone()));
    }
    store.patch_settings(Some(&ui), patch);

    ui.send(UiEvent::GcalAuthDone {
        ok: true,
        email: email.clone(),
        message: if email.is_empty() {
            "Terhubung ke Google Calendar.".to_string()
        } else {
            format!("Terhubung sebagai {}", email)
        },
    });

    let _ = sync_events(&store, &ui).await;
}

async fn fetch_google_email(access_token: &str) -> Option<String> {
    let resp = http_client()
        .get(GOOGLE_USERINFO_URL)
        .bearer_auth(access_token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: Value = resp.json().await.ok()?;
    val.get("email")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub const NEEDS_LOGIN_MSG: &str =
    "Sesi Google berakhir. Login ulang di Settings → Integrations → Google Calendar.";

/// These answers are final: the same token will never work again, so retrying is pointless.
fn refresh_is_dead(status: u16, body: &Value) -> bool {
    matches!(status, 400 | 401)
        && matches!(
            body.get("error").and_then(|v| v.as_str()),
            Some("invalid_grant" | "unauthorized_client" | "invalid_client")
        )
}

/// Stops the sync until the user logs in again and tells them once.
fn mark_needs_login(store: &StoreManager, ui: Option<&UiSender>, reason: &str) {
    if store.get_settings().gcal_needs_login {
        return;
    }
    let mut patch = Map::new();
    patch.insert("gcalNeedsLogin".to_string(), Value::Bool(true));
    store.patch_settings(ui, patch);
    crate::backend::logfile::append(&format!("[gcal] sync dihentikan, perlu login ulang: {reason}"));
    if let Some(ui) = ui {
        ui.send(UiEvent::NotifArrived(crate::backend::notif::internal_notice(
            "Google Calendar perlu login ulang",
            "Sinkronisasi berhenti karena sesi Google berakhir. Klik Open untuk login lagi.",
            crate::backend::notif::LINK_GCAL,
        )));
    }
}

/// Seconds until the next background sync: every minute normally, backing off to 30 minutes
/// while Google or the network keeps failing.
pub fn next_sync_delay_secs(previous: u64, ok: bool) -> u64 {
    if ok {
        60
    } else {
        (previous * 2).clamp(60, 1800)
    }
}

pub async fn ensure_valid_access_token(
    store: &StoreManager,
    ui: Option<&UiSender>,
) -> Result<String, String> {
    access_token_via(store, ui, GOOGLE_TOKEN_URL).await
}

async fn access_token_via(
    store: &StoreManager,
    ui: Option<&UiSender>,
    token_url: &str,
) -> Result<String, String> {
    let settings = store.get_settings();
    if !settings.gcal_enabled {
        return Err("Google Calendar belum dihubungkan.".to_string());
    }
    let now_s = Utc::now().timestamp();
    let current = store.read_gcal_access_token(ui);
    if !current.is_empty() && settings.gcal_token_expires_at > now_s + 60 {
        return Ok(current);
    }
    if settings.gcal_needs_login {
        return Err(NEEDS_LOGIN_MSG.to_string());
    }

    let refresh = store.read_gcal_refresh_token(ui);
    let cid = settings.gcal_client_id.trim().to_string();
    let csec = store.read_gcal_client_secret(ui);
    if refresh.is_empty() || cid.is_empty() {
        return Err("Refresh token Google tidak tersedia. Silakan hubungkan ulang.".to_string());
    }

    let mut pairs: Vec<(&str, &str)> = vec![
        ("client_id", &cid),
        ("refresh_token", &refresh),
        ("grant_type", "refresh_token"),
    ];
    if !csec.is_empty() {
        pairs.push(("client_secret", &csec));
    }
    let body = form_encode(&pairs);

    let resp = http_client()
        .post(token_url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Gagal refresh token Google: {e}"))?;

    let status = resp.status().as_u16();
    let val: Value = resp.json().await.unwrap_or(Value::Null);
    if status >= 400 {
        let desc = val
            .get("error_description")
            .or_else(|| val.get("error"))
            .and_then(|v| v.as_str())
            .unwrap_or("Refresh token ditolak");
        // Ignore the verdict when the user logged in again while this request was in flight.
        if refresh_is_dead(status, &val) && store.read_gcal_refresh_token(ui) == refresh {
            mark_needs_login(store, ui, desc);
            return Err(NEEDS_LOGIN_MSG.to_string());
        }
        return Err(format!("Sesi Google berakhir ({status}): {desc}"));
    }

    let access_token = val
        .get("access_token")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if access_token.is_empty() {
        return Err("Google tidak mengembalikan access_token baru.".to_string());
    }

    store.write_gcal_access_token(ui, &access_token);
    if let Some(new_ref) = val.get("refresh_token").and_then(|v| v.as_str()) {
        if !new_ref.is_empty() {
            store.write_gcal_refresh_token(ui, new_ref);
        }
    }
    let expires_in = val.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(3600);
    let mut patch = Map::new();
    patch.insert(
        "gcalTokenExpiresAt".to_string(),
        json!(now_s + expires_in.saturating_sub(60).max(60)),
    );
    store.patch_settings(ui, patch);
    Ok(access_token)
}

#[derive(Debug, Clone)]
struct GoogleCalendarMeta {
    id: String,
    name: String,
    color: String,
}

fn strip_simple_html(raw: &str) -> String {
    let pre = raw
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("</p>", "\n")
        .replace("</div>", "\n")
        .replace("</li>", "\n");
    let mut out = String::with_capacity(pre.len());
    let mut in_tag = false;
    for ch in pre.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn extract_meeting_uri(item: &Value) -> String {
    if let Some(h) = item.get("hangoutLink").and_then(|v| v.as_str()) {
        let t = h.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(eps) = item
        .get("conferenceData")
        .and_then(|c| c.get("entryPoints"))
        .and_then(|e| e.as_array())
    {
        for ep in eps {
            let etype = ep
                .get("entryPointType")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if etype == "video" || etype.is_empty() {
                if let Some(uri) = ep.get("uri").and_then(|v| v.as_str()) {
                    let t = uri.trim();
                    if !t.is_empty() {
                        return t.to_string();
                    }
                }
            }
        }
    }
    String::new()
}

pub fn parse_google_event_item(
    item: &Value,
    cal_id: &str,
    cal_name: &str,
    cal_color: &str,
) -> Option<CalendarEvent> {
    if item.get("status").and_then(|v| v.as_str()) == Some("cancelled") {
        return None;
    }
    let gid = item.get("id").and_then(|v| v.as_str())?.trim();
    if gid.is_empty() {
        return None;
    }
    let title = item
        .get("summary")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("(Tanpa Judul)")
        .to_string();

    let start_obj = item.get("start")?;
    let end_obj = item.get("end");

    let (date, time, end_time, at, end_at) = if let Some(dt_str) =
        start_obj.get("dateTime").and_then(|v| v.as_str())
    {
        let start_local = DateTime::parse_from_rfc3339(dt_str)
            .ok()?
            .with_timezone(&Local);
        let end_local = end_obj
            .and_then(|e| e.get("dateTime"))
            .and_then(|v| v.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.with_timezone(&Local));

        (
            start_local.format("%Y-%m-%d").to_string(),
            start_local.format("%H:%M").to_string(),
            end_local
                .map(|d| d.format("%H:%M").to_string())
                .unwrap_or_default(),
            start_local.timestamp_millis(),
            end_local.map(|d| d.timestamp_millis()).unwrap_or(0),
        )
    } else if let Some(d_str) = start_obj.get("date").and_then(|v| v.as_str()) {
        let nd = NaiveDate::parse_from_str(d_str.trim(), "%Y-%m-%d").ok()?;
        let at_ms = nd
            .and_hms_opt(0, 0, 0)
            .and_then(|ndt| Local.from_local_datetime(&ndt).single())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);
        let end_ms = end_obj
            .and_then(|e| e.get("date"))
            .and_then(|v| v.as_str())
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .and_then(|ndt| Local.from_local_datetime(&ndt).single())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(0);
        (d_str.trim().to_string(), String::new(), String::new(), at_ms, end_ms)
    } else {
        return None;
    };

    let desc_raw = item
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let mut note = strip_simple_html(desc_raw);
    let meet_uri = extract_meeting_uri(item);
    if !meet_uri.is_empty() && !note.contains(&meet_uri) {
        if note.is_empty() {
            note = meet_uri;
        } else {
            note.push('\n');
            note.push_str(&meet_uri);
        }
    }

    let location = item
        .get("location")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let organizer = item
        .get("organizer")
        .and_then(|o| {
            o.get("displayName")
                .or_else(|| o.get("email"))
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let attendees: Vec<String> = item
        .get("attendees")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|x| !x.get("resource").and_then(|r| r.as_bool()).unwrap_or(false))
                .filter_map(|x| {
                    x.get("displayName")
                        .or_else(|| x.get("email"))
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    let html_link = item
        .get("htmlLink")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    Some(CalendarEvent {
        id: format!("gcal:{}:{}", cal_id, gid),
        title,
        at,
        date,
        time,
        end_time,
        end_at,
        note,
        gcal_id: gid.to_string(),
        gcal_calendar_id: cal_id.to_string(),
        calendar_name: cal_name.to_string(),
        calendar_color: cal_color.to_string(),
        location,
        organizer,
        attendees,
        html_link,
    })
}

pub fn merge_gcal_events(existing: &[CalendarEvent], fetched: Vec<CalendarEvent>) -> Vec<CalendarEvent> {
    let mut merged: Vec<CalendarEvent> = existing
        .iter()
        .filter(|e| e.gcal_id.trim().is_empty())
        .cloned()
        .collect();
    merged.extend(fetched);
    merged.sort_by_key(|e| e.at);
    merged
}

async fn fetch_calendar_list(
    token: &str,
    fallback_id: &str,
) -> Result<Vec<GoogleCalendarMeta>, (u16, String)> {
    let url = format!("{}/users/me/calendarList?minAccessRole=reader", GCAL_API_BASE);
    let resp = http_client()
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| (0u16, format!("Koneksi Google gagal: {e}")))?;
    let status = resp.status().as_u16();
    let val: Value = resp.json().await.unwrap_or(Value::Null);
    if status >= 400 {
        let msg = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|v| v.as_str())
            .or_else(|| val.get("error_description").and_then(|v| v.as_str()))
            .unwrap_or("calendarList gagal")
            .to_string();
        return Err((status, msg));
    }

    if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
        let mut with_primary: Vec<(bool, GoogleCalendarMeta)> = items
            .iter()
            .filter(|c| !c.get("hidden").and_then(|v| v.as_bool()).unwrap_or(false))
            .filter(|c| {
                let is_primary = c.get("primary").and_then(|v| v.as_bool()).unwrap_or(false);
                let selected = c.get("selected").and_then(|v| v.as_bool()).unwrap_or(true);
                let role = c.get("accessRole").and_then(|v| v.as_str()).unwrap_or("");
                is_primary || selected || role == "owner" || role == "writer"
            })
            .filter_map(|c| {
                let id = c.get("id")?.as_str()?.trim().to_string();
                if id.is_empty() {
                    return None;
                }
                let is_primary = c
                    .get("primary")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let name = c
                    .get("summaryOverride")
                    .or_else(|| c.get("summary"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(if is_primary { "Primary" } else { "Google" })
                    .to_string();
                let color = c
                    .get("backgroundColor")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| s.starts_with('#') && s.len() == 7)
                    .unwrap_or("#38BDF8")
                    .to_string();
                Some((is_primary, GoogleCalendarMeta { id, name, color }))
            })
            .collect();
        with_primary.sort_by_key(|(is_p, _)| !*is_p);
        let list: Vec<GoogleCalendarMeta> =
            with_primary.into_iter().take(25).map(|(_, m)| m).collect();
        if !list.is_empty() {
            return Ok(list);
        }
    }

    let fid = if fallback_id.trim().is_empty() {
        "primary"
    } else {
        fallback_id.trim()
    };
    Ok(vec![GoogleCalendarMeta {
        id: fid.to_string(),
        name: "Primary".to_string(),
        color: "#F59E0B".to_string(),
    }])
}

fn friendly_gcal_sync_error(status: u16, raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if status == 401 {
        return "Sesi Google kedaluwarsa (401). Putuskan lalu hubungkan ulang Google Calendar."
            .to_string();
    }
    if status == 403
        && (low.contains("insufficient")
            || low.contains("permission")
            || low.contains("scope"))
    {
        return "Izin Google Calendar kurang (403). Putuskan di Settings lalu hubungkan ulang & centang akses Google Calendar.".to_string();
    }
    if status == 403
        && (low.contains("accessnotconfigured")
            || low.contains("not enabled")
            || low.contains("has not been used"))
    {
        return "Google Calendar API belum aktif di Google Cloud Console project Anda (403)."
            .to_string();
    }
    if status > 0 {
        format!("Gagal sinkron Google ({status}): {}", raw.chars().take(90).collect::<String>())
    } else {
        format!("Gagal sinkron Google: {}", raw.chars().take(90).collect::<String>())
    }
}

pub async fn sync_events(store: &StoreManager, ui: &UiSender) -> Result<usize, String> {
    let mut token = match ensure_valid_access_token(store, Some(ui)).await {
        Ok(t) => t,
        Err(e) => {
            // `mark_needs_login` already logged this once; the calendar tab retries every 15 s.
            if e != NEEDS_LOGIN_MSG {
                crate::backend::logfile::append(&format!("[gcal] token error: {}", e));
            }
            ui.send(UiEvent::GcalSyncDone {
                ok: false,
                count: 0,
                message: e.clone(),
            });
            return Err(e);
        }
    };

    let settings = store.get_settings();
    let calendars = match fetch_calendar_list(&token, &settings.gcal_calendar_id).await {
        Ok(c) => c,
        Err((401, _)) => {
            // Force refresh once when cached access_token expired early / revoked
            let mut p = Map::new();
            p.insert("gcalTokenExpiresAt".to_string(), json!(0));
            store.patch_settings(Some(ui), p);
            token = match ensure_valid_access_token(store, Some(ui)).await {
                Ok(t) => t,
                Err(e) => {
                    crate::backend::logfile::append(&format!("[gcal] refresh-on-401 failed: {}", e));
                    ui.send(UiEvent::GcalSyncDone {
                        ok: false,
                        count: 0,
                        message: e.clone(),
                    });
                    return Err(e);
                }
            };
            match fetch_calendar_list(&token, &settings.gcal_calendar_id).await {
                Ok(c) => c,
                Err((st, msg)) => {
                    let friendly = friendly_gcal_sync_error(st, &msg);
                    crate::backend::logfile::append(&format!("[gcal] calendarList failed: {}", friendly));
                    ui.send(UiEvent::GcalSyncDone {
                        ok: false,
                        count: 0,
                        message: friendly.clone(),
                    });
                    return Err(friendly);
                }
            }
        }
        Err((st, msg)) => {
            let friendly = friendly_gcal_sync_error(st, &msg);
            crate::backend::logfile::append(&format!("[gcal] calendarList failed: {}", friendly));
            ui.send(UiEvent::GcalSyncDone {
                ok: false,
                count: 0,
                message: friendly.clone(),
            });
            return Err(friendly);
        }
    };

    let now_utc = Utc::now();
    let time_min = (now_utc - ChronoDur::days(30)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let time_max = (now_utc + ChronoDur::days(180)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    let mut fetched: Vec<CalendarEvent> = Vec::new();
    let mut succeeded_cals = 0usize;
    let mut first_err: Option<(u16, String)> = None;

    for cal in &calendars {
        let mut page_token = String::new();
        let mut cal_ok = false;
        for _page in 0..4 {
            let mut pairs = vec![
                ("singleEvents", "true"),
                ("orderBy", "startTime"),
                ("timeMin", &time_min),
                ("timeMax", &time_max),
                ("maxResults", "250"),
            ];
            if !page_token.is_empty() {
                pairs.push(("pageToken", &page_token));
            }
            let range_qs = form_encode(&pairs);
            let url = format!(
                "{}/calendars/{}/events?{}",
                GCAL_API_BASE,
                urlencode(&cal.id),
                range_qs
            );
            let resp = match http_client().get(&url).bearer_auth(&token).send().await {
                Ok(r) => r,
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some((0, e.to_string()));
                    }
                    break;
                }
            };
            let st = resp.status().as_u16();
            let val: Value = resp.json().await.unwrap_or(Value::Null);
            if st >= 400 {
                let msg = val
                    .get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("events request gagal")
                    .to_string();
                if first_err.is_none() {
                    first_err = Some((st, msg));
                }
                break;
            }
            cal_ok = true;
            if let Some(items) = val.get("items").and_then(|v| v.as_array()) {
                for item in items {
                    if let Some(ev) = parse_google_event_item(item, &cal.id, &cal.name, &cal.color) {
                        fetched.push(ev);
                    }
                }
            }
            page_token = val
                .get("nextPageToken")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if page_token.is_empty() {
                break;
            }
        }
        if cal_ok {
            succeeded_cals += 1;
        }
    }

    if succeeded_cals == 0 {
        let (st, msg) = first_err.unwrap_or((0, "Tidak ada kalender yang berhasil disinkron".to_string()));
        let friendly = friendly_gcal_sync_error(st, &msg);
        crate::backend::logfile::append(&format!("[gcal] sync failed across {} calendars: {}", calendars.len(), friendly));
        ui.send(UiEvent::GcalSyncDone {
            ok: false,
            count: 0,
            message: friendly.clone(),
        });
        return Err(friendly);
    }

    let count = fetched.len();
    crate::backend::logfile::append(&format!(
        "[gcal] synced {} events across {}/{} calendars",
        count,
        succeeded_cals,
        calendars.len()
    ));

    let existing: Vec<CalendarEvent> =
        serde_json::from_value(store.get("calendarEvents")).unwrap_or_default();
    let merged = merge_gcal_events(&existing, fetched);
    if let Ok(v) = serde_json::to_value(&merged) {
        store.set(Some(ui), "calendarEvents", v);
    }

    // Keep upcoming timed Google events in reminders so meeting alerts & Join banners fire.
    let now_ms = now_unix_ms();
    let existing_rems: Vec<ReminderItem> =
        serde_json::from_value(store.get("reminders")).unwrap_or_default();
    let mut next_rems: Vec<ReminderItem> = existing_rems
        .into_iter()
        .filter(|r| !r.id.starts_with("gcal:"))
        .collect();
    for ev in &merged {
        if !ev.gcal_id.is_empty() && !ev.time.is_empty() && ev.at > now_ms {
            next_rems.push(ReminderItem {
                id: ev.id.clone(),
                at: ev.at,
                message: ev.title.clone(),
            });
        }
    }
    if let Ok(v) = serde_json::to_value(&next_rems) {
        store.set(Some(ui), "reminders", v);
    }

    let mut patch = Map::new();
    patch.insert("gcalLastSyncMs".to_string(), json!(now_ms));
    store.patch_settings(Some(ui), patch);

    ui.send(UiEvent::GcalSyncDone {
        ok: true,
        count,
        message: format!("Sinkron selesai · {} event", count),
    });
    Ok(count)
}

fn event_rfc3339_bounds(ev: &CalendarEvent) -> (String, String) {
    let start_dt = Local
        .timestamp_millis_opt(ev.at)
        .single()
        .or_else(|| {
            let iso = format!(
                "{}T{}",
                ev.date,
                if ev.time.is_empty() { "09:00" } else { &ev.time }
            );
            NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M")
                .ok()
                .and_then(|n| Local.from_local_datetime(&n).single())
        })
        .unwrap_or_else(Local::now);
    let end_dt = if ev.end_at > ev.at {
        Local
            .timestamp_millis_opt(ev.end_at)
            .single()
            .unwrap_or_else(|| start_dt + ChronoDur::hours(1))
    } else if !ev.end_time.is_empty() {
        let iso = format!("{}T{}", ev.date, ev.end_time);
        NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M")
            .ok()
            .and_then(|n| Local.from_local_datetime(&n).single())
            .filter(|d| *d > start_dt)
            .unwrap_or_else(|| start_dt + ChronoDur::hours(1))
    } else {
        start_dt + ChronoDur::hours(1)
    };
    (start_dt.to_rfc3339(), end_dt.to_rfc3339())
}

pub async fn push_create_event(store: StoreManager, ui: UiSender, ev: CalendarEvent) {
    let settings = store.get_settings();
    if !settings.gcal_enabled {
        return;
    }
    let Ok(token) = ensure_valid_access_token(&store, Some(&ui)).await else {
        return;
    };
    let cal_id = if ev.gcal_calendar_id.trim().is_empty() {
        if settings.gcal_calendar_id.trim().is_empty() {
            "primary".to_string()
        } else {
            settings.gcal_calendar_id.clone()
        }
    } else {
        ev.gcal_calendar_id.clone()
    };

    let (start_iso, end_iso) = event_rfc3339_bounds(&ev);
    let mut body = json!({
        "summary": ev.title,
        "description": ev.note,
        "start": { "dateTime": start_iso },
        "end": { "dateTime": end_iso },
    });
    if !ev.location.trim().is_empty() {
        body["location"] = json!(ev.location);
    }

    let url = format!("{}/calendars/{}/events", GCAL_API_BASE, urlencode(&cal_id));
    let Ok(resp) = http_client()
        .post(&url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
    else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    let Ok(created) = resp.json::<Value>().await else {
        return;
    };
    let Some(gid) = created.get("id").and_then(|v| v.as_str()) else {
        return;
    };
    let html_link = created
        .get("htmlLink")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut list: Vec<CalendarEvent> =
        serde_json::from_value(store.get("calendarEvents")).unwrap_or_default();
    if let Some(target) = list.iter_mut().find(|x| x.id == ev.id) {
        target.gcal_id = gid.to_string();
        target.gcal_calendar_id = cal_id;
        if target.calendar_name.is_empty() {
            target.calendar_name = "Google".to_string();
        }
        if target.calendar_color.is_empty() {
            target.calendar_color = "#F59E0B".to_string();
        }
        if !html_link.is_empty() {
            target.html_link = html_link;
        }
        if let Ok(v) = serde_json::to_value(&list) {
            store.set(Some(&ui), "calendarEvents", v);
        }
    }
}

pub async fn push_update_event(store: StoreManager, ui: UiSender, ev: CalendarEvent) {
    let settings = store.get_settings();
    if !settings.gcal_enabled || ev.gcal_id.trim().is_empty() {
        return;
    }
    let Ok(token) = ensure_valid_access_token(&store, Some(&ui)).await else {
        return;
    };
    let cal_id = if ev.gcal_calendar_id.trim().is_empty() {
        "primary"
    } else {
        ev.gcal_calendar_id.trim()
    };
    let (start_iso, end_iso) = event_rfc3339_bounds(&ev);
    let body = json!({
        "summary": ev.title,
        "description": ev.note,
        "location": ev.location,
        "start": { "dateTime": start_iso },
        "end": { "dateTime": end_iso },
    });
    let url = format!(
        "{}/calendars/{}/events/{}",
        GCAL_API_BASE,
        urlencode(cal_id),
        urlencode(&ev.gcal_id)
    );
    let _ = http_client()
        .patch(&url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await;
}

pub async fn push_delete_event(
    store: StoreManager,
    ui: UiSender,
    gcal_calendar_id: String,
    gcal_id: String,
) {
    let settings = store.get_settings();
    if !settings.gcal_enabled || gcal_id.trim().is_empty() {
        return;
    }
    let Ok(token) = ensure_valid_access_token(&store, Some(&ui)).await else {
        return;
    };
    let cal_id = if gcal_calendar_id.trim().is_empty() {
        "primary"
    } else {
        gcal_calendar_id.trim()
    };
    let url = format!(
        "{}/calendars/{}/events/{}",
        GCAL_API_BASE,
        urlencode(cal_id),
        urlencode(&gcal_id)
    );
    let _ = http_client().delete(&url).bearer_auth(&token).send().await;
}

pub fn disconnect(store: &StoreManager, ui: &UiSender) {
    store.write_gcal_access_token(Some(ui), "");
    store.write_gcal_refresh_token(Some(ui), "");
    let mut patch = Map::new();
    patch.insert("gcalEnabled".to_string(), Value::Bool(false));
    patch.insert("gcalNeedsLogin".to_string(), Value::Bool(false));
    patch.insert("gcalAccountEmail".to_string(), Value::String(String::new()));
    patch.insert("gcalTokenExpiresAt".to_string(), json!(0));
    patch.insert("gcalLastSyncMs".to_string(), json!(0));
    store.patch_settings(Some(ui), patch);

    let events: Vec<CalendarEvent> =
        serde_json::from_value(store.get("calendarEvents")).unwrap_or_default();
    let local_only: Vec<CalendarEvent> = events
        .into_iter()
        .filter(|e| e.gcal_id.trim().is_empty())
        .collect();
    if let Ok(v) = serde_json::to_value(local_only) {
        store.set(Some(ui), "calendarEvents", v);
    }

    let rems: Vec<ReminderItem> =
        serde_json::from_value(store.get("reminders")).unwrap_or_default();
    let local_rems: Vec<ReminderItem> = rems
        .into_iter()
        .filter(|r| !r.id.starts_with("gcal:"))
        .collect();
    if let Ok(v) = serde_json::to_value(local_rems) {
        store.set(Some(ui), "reminders", v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers each request with the next canned body and counts them.
    fn token_server(answers: Vec<(u16, &'static str)>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/token", l.local_addr().unwrap());
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = Arc::clone(&hits);
        std::thread::spawn(move || {
            for (status, body) in answers {
                let Ok((mut s, _)) = l.accept() else { return };
                h.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, hits)
    }

    fn logged_in_store(name: &str) -> StoreManager {
        let dir = std::env::temp_dir().join(format!("selabar-gcal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = StoreManager::new_in_dir(&dir);
        let patch = json!({ "gcalEnabled": true, "gcalClientId": "cid" });
        store.patch_settings(None, patch.as_object().cloned().unwrap());
        store.write_gcal_refresh_token(None, "refresh-lama");
        store
    }

    #[tokio::test]
    async fn revoked_token_stops_retrying_and_notifies_once() {
        let store = logged_in_store("dead");
        let (ui, rx) = UiSender::pair();
        let revoked = r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#;
        let (url, hits) = token_server(vec![(400, revoked), (400, revoked)]);
        for _ in 0..5 {
            let e = access_token_via(&store, Some(&ui), &url).await.unwrap_err();
            assert_eq!(e, NEEDS_LOGIN_MSG);
        }
        assert_eq!(hits.load(Ordering::SeqCst), 1, "Google must be asked only once");
        let notices = rx.try_iter().filter(|e| matches!(e, UiEvent::NotifArrived(_))).count();
        assert_eq!(notices, 1);
        let _ = std::fs::remove_dir_all(store.data_dir());
    }

    #[tokio::test]
    async fn temporary_google_errors_do_not_log_the_user_out() {
        let store = logged_in_store("temp");
        let ok = r#"{"access_token":"baru","expires_in":3600}"#;
        let (url, hits) = token_server(vec![(503, "{}"), (429, r#"{"error":"rate_limit"}"#), (200, ok)]);
        assert!(access_token_via(&store, None, &url).await.is_err());
        assert!(access_token_via(&store, None, &url).await.is_err());
        assert!(!store.get_settings().gcal_needs_login);
        assert_eq!(access_token_via(&store, None, &url).await.unwrap(), "baru");
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        let _ = std::fs::remove_dir_all(store.data_dir());
    }

    #[test]
    fn sync_backs_off_while_failing_and_recovers() {
        let mut d = 60;
        let seen: Vec<u64> = (0..7)
            .map(|_| {
                d = next_sync_delay_secs(d, false);
                d
            })
            .collect();
        assert_eq!(seen, [120, 240, 480, 960, 1800, 1800, 1800]);
        assert_eq!(next_sync_delay_secs(d, true), 60);
    }

    #[test]
    fn pkce_s256_matches_rfc7636_test_vector() {
        // RFC 7636 Appendix B test vector
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_s256_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn parses_timed_and_allday_google_calendar_events() {
        let timed = json!({
            "id": "evt123",
            "summary": "Makan siang bareng klien",
            "description": "<p>Bahas kontrak tahun depan.<br>Bawa proposal versi 3.</p>",
            "location": "Kemang Village, Jakarta",
            "htmlLink": "https://www.google.com/calendar/event?eid=abc",
            "hangoutLink": "https://meet.google.com/abc-defg-hij",
            "organizer": { "displayName": "Rina Putri", "email": "rina@example.com" },
            "attendees": [
                { "displayName": "Rina Putri", "email": "rina@example.com" },
                { "displayName": "Andi Pratama", "email": "andi@example.com" },
                { "email": "ruang@resource.calendar.google.com", "resource": true }
            ],
            "start": { "dateTime": "2026-10-21T12:30:00+07:00" },
            "end": { "dateTime": "2026-10-21T13:30:00+07:00" }
        });
        let ev = parse_google_event_item(&timed, "primary", "Pribadi", "#F59E0B").unwrap();
        assert_eq!(ev.id, "gcal:primary:evt123");
        assert_eq!(ev.title, "Makan siang bareng klien");
        assert_eq!(ev.location, "Kemang Village, Jakarta");
        assert_eq!(ev.organizer, "Rina Putri");
        assert_eq!(ev.attendees, vec!["Rina Putri", "Andi Pratama"]);
        assert_eq!(ev.calendar_name, "Pribadi");
        assert_eq!(ev.calendar_color, "#F59E0B");
        assert!(ev.note.contains("Bahas kontrak tahun depan."));
        assert!(ev.note.contains("https://meet.google.com/abc-defg-hij"));
        assert_eq!(ev.html_link, "https://www.google.com/calendar/event?eid=abc");

        let allday = json!({
            "id": "all1",
            "summary": "Company Retreat",
            "start": { "date": "2026-10-22" },
            "end": { "date": "2026-10-23" }
        });
        let ev_day = parse_google_event_item(&allday, "work@group", "Work", "#22C55E").unwrap();
        assert_eq!(ev_day.date, "2026-10-22");
        assert_eq!(ev_day.time, "");
        assert_eq!(ev_day.end_time, "");
    }

    #[test]
    fn merge_gcal_events_preserves_local_events_and_replaces_old_google() {
        let existing = vec![
            CalendarEvent {
                id: "local-1".into(),
                title: "Local Task".into(),
                at: 200,
                ..Default::default()
            },
            CalendarEvent {
                id: "gcal:primary:old".into(),
                title: "Deleted On Google".into(),
                at: 100,
                gcal_id: "old".into(),
                ..Default::default()
            },
        ];
        let fetched = vec![CalendarEvent {
            id: "gcal:primary:new".into(),
            title: "Fresh Event".into(),
            at: 150,
            gcal_id: "new".into(),
            ..Default::default()
        }];
        let merged = merge_gcal_events(&existing, fetched);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "gcal:primary:new");
        assert_eq!(merged[1].id, "local-1");
    }
}

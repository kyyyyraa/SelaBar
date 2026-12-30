use crate::events::{AiLimitItem, AiUsageWindow};
use chrono::{DateTime, Duration as ChronoDur, Local, NaiveDate, TimeZone, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const CLAUDE_5H_REF_TOKENS: f32 = 500_000.0;
const GEMINI_DAILY_REQ_LIMIT: f32 = 1_000.0;
const MAX_FILES_PER_PROVIDER: usize = 40;
const MAX_FILE_READ_BYTES: usize = 8 * 1024 * 1024;
const OAUTH_CACHE_TTL_SECS: u64 = 300;
const AGY_CACHE_TTL_SECS: u64 = 300;
const AGY_FAIL_BACKOFF_SECS: u64 = 120;
const AGY_AUTH_BACKOFF_SECS: u64 = 600;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const STARTF_FORCEOFFFEEDBACK: u32 = 0x0000_0080;
const PROC_THREAD_ATTRIBUTE_HANDLE_LIST_RAW: usize = 0x0002_0002;

#[derive(Debug, Clone)]
pub struct ClaudeOAuthWindow {
    pub used_pct: f32,
    pub resets_at_secs: Option<u64>,
    pub label: String,
}

#[derive(Debug, Clone)]
struct ClaudeOAuthSnapshot {
    fetched_at_secs: u64,
    five_hour: Option<ClaudeOAuthWindow>,
    seven_day: Option<ClaudeOAuthWindow>,
    monthly: Option<ClaudeOAuthWindow>,
}

#[derive(Debug, Clone)]
struct AgyCacheState {
    attempted_at_secs: u64,
    item: Option<AiLimitItem>,
    auth_required: bool,
}

fn oauth_cache() -> &'static Mutex<Option<ClaudeOAuthSnapshot>> {
    static CELL: OnceLock<Mutex<Option<ClaudeOAuthSnapshot>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

fn agy_cache() -> &'static Mutex<Option<AgyCacheState>> {
    static CELL: OnceLock<Mutex<Option<AgyCacheState>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

static AGY_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

fn find_binary_path(names: &[&str], extra_localappdata: Option<&str>) -> Option<PathBuf> {
    let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|pv| std::env::split_paths(&pv).collect())
        .unwrap_or_default();

    // Always prefer native `.exe` across PATH and %LOCALAPPDATA% before any `.cmd`/script wrapper.
    if let Some(exe_name) = names.iter().find(|n| n.to_ascii_lowercase().ends_with(".exe")) {
        for dir in &path_dirs {
            let p = dir.join(exe_name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(rel) = extra_localappdata {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let p = PathBuf::from(local).join(rel);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for name in names {
        for dir in &path_dirs {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn user_home() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn binary_on_path(names: &[&str]) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            if dir.join(name).is_file() {
                return true;
            }
        }
    }
    false
}

fn extra_cli_exists(home: Option<&Path>, rels: &[&str]) -> bool {
    if let Some(h) = home {
        for r in rels {
            if h.join(r).is_file() {
                return true;
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let npm = PathBuf::from(appdata).join("npm");
        for r in rels {
            if let Some(fname) = Path::new(r).file_name() {
                if npm.join(fname).is_file() {
                    return true;
                }
            }
        }
    }
    false
}

pub fn format_reset_countdown(secs_remaining: i64) -> String {
    if secs_remaining <= 0 {
        return "Reset".to_string();
    }
    let mins = (secs_remaining + 59) / 60;
    if mins < 60 {
        return format!("Resets in {}m", mins.max(1));
    }
    let hrs = mins / 60;
    let rem_m = mins % 60;
    if hrs < 24 {
        if rem_m == 0 {
            format!("Resets in {}h", hrs)
        } else {
            format!("Resets in {}h {}m", hrs, rem_m)
        }
    } else {
        let days = hrs / 24;
        let rem_h = hrs % 24;
        if rem_h == 0 {
            format!("Resets in {}d", days)
        } else {
            format!("Resets in {}d {}h", days, rem_h)
        }
    }
}

pub fn format_short_reset(secs_remaining: i64) -> String {
    if secs_remaining <= 0 {
        return "Reset".to_string();
    }
    let mins = (secs_remaining + 59) / 60;
    if mins < 60 {
        return format!("{}m", mins.max(1));
    }
    let hrs = mins / 60;
    let rem_m = mins % 60;
    if hrs < 24 {
        if rem_m == 0 {
            format!("{}h", hrs)
        } else {
            format!("{}h {}m", hrs, rem_m)
        }
    } else {
        let days = hrs / 24;
        let rem_h = hrs % 24;
        if rem_h == 0 {
            format!("{}d", days)
        } else {
            format!("{}d {}h", days, rem_h)
        }
    }
}

pub fn format_window_minutes(mins: i64) -> String {
    if mins <= 0 {
        return "Quota".to_string();
    }
    if mins >= 40_000 {
        return "30d".to_string();
    }
    if mins >= 10_080 {
        let weeks = (mins + 5040) / 10_080;
        if weeks == 1 {
            "Weekly".to_string()
        } else {
            format!("{} weeks", weeks)
        }
    } else if mins >= 1_440 {
        let days = (mins + 720) / 1_440;
        if days == 1 {
            "Daily".to_string()
        } else {
            format!("{} days", days)
        }
    } else if mins >= 60 {
        let hrs = (mins + 30) / 60;
        format!("{} hours", hrs)
    } else {
        format!("{} min", mins)
    }
}

pub fn format_window_short(mins: i64) -> String {
    if mins <= 0 {
        return "Quota".to_string();
    }
    if mins >= 40_000 {
        return "30d".to_string();
    }
    if mins >= 10_080 {
        let weeks = (mins + 5040) / 10_080;
        if weeks == 1 {
            "7d".to_string()
        } else {
            format!("{}d", weeks * 7)
        }
    } else if mins >= 1_440 {
        let days = (mins + 720) / 1_440;
        format!("{}d", days)
    } else if mins >= 60 {
        let hrs = (mins + 30) / 60;
        format!("{}h", hrs)
    } else {
        format!("{}m", mins)
    }
}

pub fn fmt_compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{}k", (tokens + 500) / 1_000)
    } else {
        tokens.to_string()
    }
}

fn collect_recent_files(
    root: &Path,
    exts: &[&str],
    max_age_secs: Option<u64>,
    limit: usize,
) -> Vec<PathBuf> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut stack = vec![root.to_path_buf()];
    let mut found: Vec<(SystemTime, PathBuf)> = Vec::new();
    let cutoff = max_age_secs.and_then(|s| SystemTime::now().checked_sub(Duration::from_secs(s)));

    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                let name_low = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                if !exts.iter().any(|e| name_low.ends_with(e)) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    continue;
                };
                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                if let Some(cut) = cutoff {
                    if modified < cut {
                        continue;
                    }
                }
                found.push((modified, p));
            }
        }
    }

    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.into_iter().take(limit).map(|(_, p)| p).collect()
}

fn read_tail_text(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len as usize > MAX_FILE_READ_BYTES {
        let _ = f.seek(SeekFrom::End(-(MAX_FILE_READ_BYTES as i64)));
    }
    let mut buf = Vec::with_capacity((len as usize).min(MAX_FILE_READ_BYTES));
    f.read_to_end(&mut buf).ok()?;
    let s = String::from_utf8_lossy(&buf);
    if len as usize > MAX_FILE_READ_BYTES {
        if let Some(pos) = s.find('\n') {
            return Some(s[pos + 1..].to_string());
        }
    }
    Some(s.into_owned())
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CodexWindowBucket {
    pub used_percent: f64,
    pub window_minutes: i64,
    pub resets_at: i64,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct CodexRateSnapshot {
    pub used_percent: f64,
    pub window_minutes: i64,
    pub resets_at: i64,
    pub secondary: Option<CodexWindowBucket>,
    pub total_tokens: u64,
    pub plan_type: String,
}

fn parse_codex_bucket(obj: &Value) -> Option<CodexWindowBucket> {
    if !obj.is_object() {
        return None;
    }
    let used_percent = obj.get("used_percent").and_then(|x| x.as_f64())?;
    let window_minutes = obj
        .get("window_minutes")
        .and_then(|x| x.as_i64())
        .unwrap_or(300);
    let resets_at = obj.get("resets_at").and_then(|x| x.as_i64()).unwrap_or(0);
    Some(CodexWindowBucket {
        used_percent,
        window_minutes,
        resets_at,
    })
}

pub fn parse_codex_session_jsonl(content: &str) -> Option<CodexRateSnapshot> {
    let mut latest: Option<CodexRateSnapshot> = None;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("token_count") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(payload) = v.get("payload") else {
            continue;
        };
        if payload.get("type").and_then(|x| x.as_str()) != Some("token_count") {
            continue;
        }
        let total_tokens = payload
            .get("info")
            .and_then(|i| i.get("total_token_usage"))
            .and_then(|t| t.get("total_tokens"))
            .and_then(|n| n.as_u64())
            .unwrap_or(0);

        if let Some(rl) = payload.get("rate_limits") {
            let plan_type = rl
                .get("plan_type")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let primary = rl.get("primary").and_then(parse_codex_bucket);
            let secondary = rl.get("secondary").and_then(parse_codex_bucket);
            let main_b = primary.clone().or_else(|| secondary.clone());
            let alt_b = if primary.is_some() { secondary } else { None };
            if let Some(p) = main_b {
                latest = Some(CodexRateSnapshot {
                    used_percent: p.used_percent,
                    window_minutes: p.window_minutes,
                    resets_at: p.resets_at,
                    secondary: alt_b,
                    total_tokens,
                    plan_type,
                });
            }
        }
    }
    latest
}

pub fn build_codex_limit_item(snap: &CodexRateSnapshot, now_s: i64) -> AiLimitItem {
    let to_window = |b: &CodexWindowBucket| -> AiUsageWindow {
        let label = format_window_short(b.window_minutes);
        if b.resets_at == 0 || b.resets_at > now_s {
            let used_pct = (b.used_percent as f32).clamp(0.0, 100.0);
            let rem_pct = (100.0 - used_pct).clamp(0.0, 100.0);
            let reset_label = if b.resets_at > now_s {
                format_reset_countdown(b.resets_at - now_s)
            } else {
                format_window_minutes(b.window_minutes)
            };
            AiUsageWindow {
                label,
                used_pct,
                remaining_pct: rem_pct,
                ring_fill: (rem_pct / 100.0).clamp(0.0, 1.0),
                reset_label,
            }
        } else {
            AiUsageWindow {
                label,
                used_pct: 0.0,
                remaining_pct: 100.0,
                ring_fill: 1.0,
                reset_label: "Reset".to_string(),
            }
        }
    };

    let primary_b = CodexWindowBucket {
        used_percent: snap.used_percent,
        window_minutes: snap.window_minutes,
        resets_at: snap.resets_at,
    };

    let (outer_w, inner_w) = if let Some(ref sec_b) = snap.secondary {
        // Put longer window (7d/30d) on outer ring, shorter window (5h) on inner ring
        if sec_b.window_minutes >= primary_b.window_minutes {
            (to_window(sec_b), Some(to_window(&primary_b)))
        } else {
            (to_window(&primary_b), Some(to_window(sec_b)))
        }
    } else {
        // Single-window subscription (e.g. Free 30-day monthly plan without 5h bucket)
        (to_window(&primary_b), None)
    };

    let plan_clean = if snap.plan_type.trim().is_empty() {
        String::new()
    } else {
        let mut chars = snap.plan_type.trim().chars();
        match chars.next() {
            Some(c) => format!("{}{}", c.to_uppercase(), chars.as_str().to_ascii_lowercase()),
            None => String::new(),
        }
    };
    let win_summary = match &inner_w {
        Some(inn) => format!("{} + {}", inn.label, outer_w.label),
        None => outer_w.label.clone(),
    };
    let plan_label = if plan_clean.is_empty() {
        win_summary.clone()
    } else {
        format!("{} · {}", plan_clean, win_summary)
    };

    let detail = match &inner_w {
        Some(inn) => format!(
            "{} · {}: {:.0}% ({}) · {}: {:.0}% ({})",
            plan_label,
            inn.label,
            inn.remaining_pct,
            inn.reset_label,
            outer_w.label,
            outer_w.remaining_pct,
            outer_w.reset_label
        ),
        None => format!(
            "{} · {}: {:.0}% left · {}",
            plan_label, outer_w.label, outer_w.remaining_pct, outer_w.reset_label
        ),
    };

    let lead = inner_w.as_ref().unwrap_or(&outer_w);
    AiLimitItem {
        id: "codex".to_string(),
        provider: "codex".to_string(),
        label: "GPT / Codex".to_string(),
        window: win_summary,
        plan_label,
        used_pct: lead.used_pct,
        ring_fill: lead.ring_fill,
        center_text: format!("{:.0}%", lead.remaining_pct),
        reset_label: lead.reset_label.clone(),
        detail,
        installed: true,
        outer_window: Some(outer_w),
        inner_window: inner_w,
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ClaudeLocalUsage {
    pub tokens_5h: u64,
    pub msgs_5h: u32,
    pub tokens_today: u64,
    pub msgs_today: u32,
}

pub fn accumulate_claude_jsonl(
    content: &str,
    now_utc: DateTime<Utc>,
    today_local: NaiveDate,
    seen_ids: &mut HashSet<String>,
    acc: &mut ClaudeLocalUsage,
) {
    let cut_5h = now_utc - ChronoDur::hours(5);
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("\"usage\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
            continue;
        }
        let Some(msg) = v.get("message") else {
            continue;
        };
        let model = msg.get("model").and_then(|x| x.as_str()).unwrap_or("");
        if model == "<synthetic>" {
            continue;
        }
        let Some(usage) = msg.get("usage") else {
            continue;
        };
        let dedup_id = msg
            .get("id")
            .and_then(|x| x.as_str())
            .or_else(|| v.get("requestId").and_then(|x| x.as_str()))
            .or_else(|| v.get("uuid").and_then(|x| x.as_str()));
        if let Some(id) = dedup_id {
            if !seen_ids.insert(id.to_string()) {
                continue;
            }
        }

        let Some(ts_raw) = v.get("timestamp").and_then(|x| x.as_str()) else {
            continue;
        };
        let Ok(dt) = DateTime::parse_from_rfc3339(ts_raw) else {
            continue;
        };
        let dt_utc = dt.with_timezone(&Utc);
        let dt_local_date = dt.with_timezone(&Local).date_naive();

        let inp = usage.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let out = usage.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
        let c_create = usage
            .get("cache_creation_input_tokens")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let c_read = usage
            .get("cache_read_input_tokens")
            .and_then(|x| x.as_u64())
            .unwrap_or(0);
        let msg_tokens = inp
            .saturating_add(out)
            .saturating_add(c_create)
            .saturating_add(c_read);

        if dt_utc >= cut_5h {
            acc.tokens_5h = acc.tokens_5h.saturating_add(msg_tokens);
            acc.msgs_5h += 1;
        }
        if dt_local_date == today_local {
            acc.tokens_today = acc.tokens_today.saturating_add(msg_tokens);
            acc.msgs_today += 1;
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GeminiLocalUsage {
    pub reqs_today: u32,
    pub tokens_today: u64,
    pub reqs_week: u32,
    pub tokens_week: u64,
    pub agy_reqs_today: u32,
    pub agy_reqs_week: u32,
    pub has_agy: bool,
}

pub fn parse_epoch_ms_history_jsonl(
    content: &str,
    now_utc: DateTime<Utc>,
    today_local: NaiveDate,
) -> (u32, u32) {
    let cut_7d = now_utc - ChronoDur::days(7);
    let mut today_cnt = 0u32;
    let mut week_cnt = 0u32;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(raw_ts) = v
            .get("timestamp")
            .or_else(|| v.get("ts"))
            .and_then(|x| x.as_i64())
        else {
            continue;
        };
        let dt_opt = if raw_ts >= 1_000_000_000_000 {
            Utc.timestamp_millis_opt(raw_ts).single()
        } else if raw_ts > 0 {
            Utc.timestamp_opt(raw_ts, 0).single()
        } else {
            None
        };
        let Some(dt_utc) = dt_opt else {
            continue;
        };
        if dt_utc >= cut_7d {
            week_cnt += 1;
        }
        if dt_utc.with_timezone(&Local).date_naive() == today_local {
            today_cnt += 1;
        }
    }
    (today_cnt, week_cnt)
}

fn gemini_entry_tokens(v: &Value) -> u64 {
    let Some(t) = v.get("tokens") else {
        return 0;
    };
    if let Some(tot) = t.get("total").and_then(|x| x.as_u64()) {
        return tot;
    }
    let inp = t.get("input").and_then(|x| x.as_u64()).unwrap_or(0);
    let out = t.get("output").and_then(|x| x.as_u64()).unwrap_or(0);
    let thoughts = t.get("thoughts").and_then(|x| x.as_u64()).unwrap_or(0);
    inp.saturating_add(out).saturating_add(thoughts)
}

pub fn collect_gemini_entries_from_str(
    content: &str,
    by_id: &mut HashMap<String, (DateTime<Utc>, u64)>,
    anon: &mut Vec<(DateTime<Utc>, u64)>,
) {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return;
    }
    if trimmed.starts_with('{') && trimmed.contains("\"messages\"") {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if let Some(arr) = v.get("messages").and_then(|x| x.as_array()) {
                for m in arr {
                    if m.get("type").and_then(|x| x.as_str()) != Some("gemini") {
                        continue;
                    }
                    let Some(ts_raw) = m.get("timestamp").and_then(|x| x.as_str()) else {
                        continue;
                    };
                    let Ok(dt) = DateTime::parse_from_rfc3339(ts_raw) else {
                        continue;
                    };
                    let toks = gemini_entry_tokens(m);
                    let dt_utc = dt.with_timezone(&Utc);
                    if let Some(id) = m.get("id").and_then(|x| x.as_str()) {
                        by_id.insert(id.to_string(), (dt_utc, toks));
                    } else {
                        anon.push((dt_utc, toks));
                    }
                }
                return;
            }
        }
    }

    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() || !l.contains("\"gemini\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if v.get("type").and_then(|x| x.as_str()) != Some("gemini") {
            continue;
        }
        let Some(ts_raw) = v.get("timestamp").and_then(|x| x.as_str()) else {
            continue;
        };
        let Ok(dt) = DateTime::parse_from_rfc3339(ts_raw) else {
            continue;
        };
        let toks = gemini_entry_tokens(&v);
        let dt_utc = dt.with_timezone(&Utc);
        if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
            by_id.insert(id.to_string(), (dt_utc, toks));
        } else {
            anon.push((dt_utc, toks));
        }
    }
}

pub fn summarize_gemini_entries(
    by_id: &HashMap<String, (DateTime<Utc>, u64)>,
    anon: &[(DateTime<Utc>, u64)],
    now_utc: DateTime<Utc>,
    today_local: NaiveDate,
) -> GeminiLocalUsage {
    let mut out = GeminiLocalUsage::default();
    let cut_7d = now_utc - ChronoDur::days(7);
    for (dt_utc, toks) in by_id.values().chain(anon.iter()) {
        if *dt_utc >= cut_7d {
            out.reqs_week += 1;
            out.tokens_week = out.tokens_week.saturating_add(*toks);
        }
        if dt_utc.with_timezone(&Local).date_naive() == today_local {
            out.reqs_today += 1;
            out.tokens_today = out.tokens_today.saturating_add(*toks);
        }
    }
    out
}

pub fn parse_claude_oauth_usage_json(body: &Value, now_s: i64) -> Option<AiLimitItem> {
    let parse_w = |key: &str, short_lbl: &str| -> Option<AiUsageWindow> {
        let w = body.get(key)?;
        let used_pct = (w.get("utilization")?.as_f64()? as f32).clamp(0.0, 100.0);
        let rem_pct = (100.0 - used_pct).clamp(0.0, 100.0);
        let resets_at = w
            .get("resets_at")
            .and_then(|x| x.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp());
        let reset_label = match resets_at {
            Some(ts) if ts > now_s => format_reset_countdown(ts - now_s),
            _ => short_lbl.to_string(),
        };
        Some(AiUsageWindow {
            label: short_lbl.to_string(),
            used_pct,
            remaining_pct: rem_pct,
            ring_fill: (rem_pct / 100.0).clamp(0.0, 1.0),
            reset_label,
        })
    };

    let w_5h = parse_w("five_hour", "5h");
    let w_7d = parse_w("seven_day", "7d").or_else(|| parse_w("seven_day_sonnet", "7d"));
    let w_30d = parse_w("thirty_day", "30d").or_else(|| parse_w("monthly", "30d"));

    let (outer_w, inner_w) = match (w_7d.or(w_30d), w_5h) {
        (Some(out), Some(inn)) => (out, Some(inn)),
        (Some(out), None) => (out, None),
        (None, Some(inn)) => (inn, None),
        (None, None) => return None,
    };

    let plan_label = match &inner_w {
        Some(inn) => format!("{} + {}", inn.label, outer_w.label),
        None => format!("{} only", outer_w.label),
    };
    let detail = match &inner_w {
        Some(inn) => format!(
            "Claude ({}) · {}: {:.0}% ({}) · {}: {:.0}% ({})",
            plan_label,
            inn.label,
            inn.remaining_pct,
            inn.reset_label,
            outer_w.label,
            outer_w.remaining_pct,
            outer_w.reset_label
        ),
        None => format!(
            "Claude ({}) · {}: {:.0}% left · {}",
            plan_label, outer_w.label, outer_w.remaining_pct, outer_w.reset_label
        ),
    };
    let lead = inner_w.as_ref().unwrap_or(&outer_w);
    Some(AiLimitItem {
        id: "claude".to_string(),
        provider: "claude".to_string(),
        label: "Claude".to_string(),
        window: plan_label.clone(),
        plan_label,
        used_pct: lead.used_pct,
        ring_fill: lead.ring_fill,
        center_text: format!("{:.0}%", lead.remaining_pct),
        reset_label: lead.reset_label.clone(),
        detail,
        installed: true,
        outer_window: Some(outer_w),
        inner_window: inner_w,
    })
}

async fn try_fetch_claude_oauth_quota(home: Option<&Path>) -> Option<ClaudeOAuthSnapshot> {
    let now_s = now_unix_secs();
    if let Ok(g) = oauth_cache().lock() {
        if let Some(cached) = g.as_ref() {
            if now_s.saturating_sub(cached.fetched_at_secs) < OAUTH_CACHE_TTL_SECS {
                return Some(cached.clone());
            }
        }
    }

    let h = home?;
    let creds_path = h.join(".claude").join(".credentials.json");
    if !creds_path.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(creds_path).ok()?;
    let json = serde_json::from_str::<Value>(&raw).ok()?;
    let oauth = json.get("claudeAiOauth")?;
    let token = oauth.get("accessToken").and_then(|x| x.as_str())?.trim();
    if token.is_empty() {
        return None;
    }
    let expires_at_ms = oauth.get("expiresAt").and_then(|x| x.as_u64()).unwrap_or(0);
    if expires_at_ms > 0 && expires_at_ms <= now_s.saturating_mul(1000) {
        return None;
    }

    let cl = reqwest::Client::builder()
        .user_agent(concat!("SelaBar/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let resp = cl
        .get("https://api.anthropic.com/api/oauth/usage")
        .header("Authorization", format!("Bearer {}", token))
        .header("anthropic-beta", "oauth-2025-04-20")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let extract = |key: &str, lbl: &str| -> Option<ClaudeOAuthWindow> {
        let w = body.get(key)?;
        let used_pct = (w.get("utilization")?.as_f64()? as f32).clamp(0.0, 100.0);
        let resets_at_secs = w
            .get("resets_at")
            .and_then(|x| x.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp().max(0) as u64);
        Some(ClaudeOAuthWindow {
            used_pct,
            resets_at_secs,
            label: lbl.to_string(),
        })
    };

    let snap = ClaudeOAuthSnapshot {
        fetched_at_secs: now_s,
        five_hour: extract("five_hour", "5h"),
        seven_day: extract("seven_day", "7d").or_else(|| extract("seven_day_sonnet", "7d")),
        monthly: extract("thirty_day", "30d").or_else(|| extract("monthly", "30d")),
    };
    if snap.five_hour.is_none() && snap.seven_day.is_none() && snap.monthly.is_none() {
        return None;
    }
    if let Ok(mut g) = oauth_cache().lock() {
        *g = Some(snap.clone());
    }
    Some(snap)
}

fn collect_claude_local(home: Option<&Path>) -> (bool, ClaudeLocalUsage) {
    let has_bin = binary_on_path(&["claude.exe", "claude.cmd", "claude"])
        || extra_cli_exists(home, &[r".local\bin\claude.exe", "claude.cmd"]);
    let has_dir = home
        .map(|h| h.join(".claude").is_dir() || h.join(".claude.json").is_file())
        .unwrap_or(false);
    let installed = has_bin || has_dir;
    if !installed {
        return (false, ClaudeLocalUsage::default());
    }

    let mut acc = ClaudeLocalUsage::default();
    let now_utc = Utc::now();
    let today = Local::now().date_naive();
    if let Some(projects_dir) = home.map(|h| h.join(".claude").join("projects")) {
        let files = collect_recent_files(
            &projects_dir,
            &[".jsonl"],
            Some(7 * 24 * 3600),
            MAX_FILES_PER_PROVIDER,
        );
        let mut seen = HashSet::new();
        for f in files {
            if let Some(txt) = read_tail_text(&f) {
                accumulate_claude_jsonl(&txt, now_utc, today, &mut seen, &mut acc);
            }
        }
    }
    if acc.msgs_today == 0 {
        if let Some(hist_path) = home.map(|h| h.join(".claude").join("history.jsonl")) {
            if hist_path.is_file() {
                if let Some(txt) = read_tail_text(&hist_path) {
                    let (hist_today, _) = parse_epoch_ms_history_jsonl(&txt, now_utc, today);
                    acc.msgs_today = hist_today;
                }
            }
        }
    }
    (true, acc)
}

fn collect_codex_local(home: Option<&Path>) -> (bool, Option<CodexRateSnapshot>) {
    let has_bin = binary_on_path(&["codex.exe", "codex.cmd", "codex"])
        || extra_cli_exists(home, &[r".local\bin\codex.exe", "codex.cmd"]);
    let has_dir = home
        .map(|h| {
            let c = h.join(".codex");
            c.join("auth.json").is_file()
                || c.join("config.toml").is_file()
                || c.join("sessions").is_dir()
        })
        .unwrap_or(false);
    let installed = has_bin || has_dir;
    if !installed {
        return (false, None);
    }

    if let Some(sessions_dir) = home.map(|h| h.join(".codex").join("sessions")) {
        let files = collect_recent_files(&sessions_dir, &[".jsonl"], None, 12);
        for f in files {
            if let Some(txt) = read_tail_text(&f) {
                if let Some(snap) = parse_codex_session_jsonl(&txt) {
                    return (true, Some(snap));
                }
            }
        }
    }
    (true, None)
}

fn collect_gemini_local(home: Option<&Path>) -> (bool, GeminiLocalUsage) {
    let has_gemini = binary_on_path(&["gemini.exe", "gemini.cmd", "gemini.ps1", "gemini"])
        || extra_cli_exists(home, &["gemini.cmd", "gemini.ps1"])
        || home
            .map(|h| {
                let g = h.join(".gemini");
                g.join("settings.json").is_file() || g.join("tmp").is_dir()
            })
            .unwrap_or(false);
    let has_agy = binary_on_path(&["agy.exe", "agy.cmd", "agy"])
        || extra_cli_exists(home, &[r".local\bin\agy.exe", "agy.cmd"])
        || home
            .map(|h| h.join(".gemini").join("antigravity-cli").is_dir())
            .unwrap_or(false);
    let installed = has_gemini || has_agy;
    if !installed {
        return (false, GeminiLocalUsage::default());
    }

    let now_utc = Utc::now();
    let today = Local::now().date_naive();
    let mut by_id = HashMap::new();
    let mut anon = Vec::new();
    if let Some(tmp_dir) = home.map(|h| h.join(".gemini").join("tmp")) {
        let files = collect_recent_files(
            &tmp_dir,
            &[".jsonl", ".json"],
            Some(7 * 24 * 3600),
            MAX_FILES_PER_PROVIDER,
        );
        for f in files {
            let fname = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !fname.starts_with("session-") {
                continue;
            }
            if let Some(txt) = read_tail_text(&f) {
                collect_gemini_entries_from_str(&txt, &mut by_id, &mut anon);
            }
        }
    }
    let mut summary = summarize_gemini_entries(&by_id, &anon, now_utc, today);
    summary.has_agy = has_agy;

    if let Some(agy_hist) = home.map(|h| {
        h.join(".gemini")
            .join("antigravity-cli")
            .join("history.jsonl")
    }) {
        if agy_hist.is_file() {
            if let Some(txt) = read_tail_text(&agy_hist) {
                let (agy_today, agy_week) = parse_epoch_ms_history_jsonl(&txt, now_utc, today);
                summary.agy_reqs_today = agy_today;
                summary.agy_reqs_week = agy_week;
                summary.reqs_today = summary.reqs_today.saturating_add(agy_today);
                summary.reqs_week = summary.reqs_week.saturating_add(agy_week);
            }
        }
    }
    (true, summary)
}

/// Parses `agy usage --json` into a single unified concentric `AiLimitItem` (`id = "agy"`),
/// automatically adapting when only weekly or only 5h buckets are present on the user's plan.
pub fn parse_agy_usage_json(raw: &str, now_secs: i64) -> Option<AiLimitItem> {
    let trimmed = raw.trim();
    let v: Value = serde_json::from_str(trimmed).ok().or_else(|| {
        let start = trimmed.find('{')?;
        let end = trimmed.rfind('}')?;
        if end > start {
            serde_json::from_str(&trimmed[start..=end]).ok()
        } else {
            None
        }
    })?;
    let groups = v
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(|g| g.as_array())?;

    let gemini_group = groups
        .iter()
        .find(|g| {
            g.get("name")
                .and_then(|x| x.as_str())
                .map(|n| n.eq_ignore_ascii_case("Gemini Models") || n.to_lowercase().contains("gemini"))
                .unwrap_or(false)
        })
        .or_else(|| groups.first())?;

    let buckets = gemini_group.get("buckets").and_then(|b| b.as_array())?;
    let third_party_note = groups
        .iter()
        .find(|g| {
            g.get("name")
                .and_then(|x| x.as_str())
                .map(|n| n.to_lowercase().contains("claude"))
                .unwrap_or(false)
        })
        .and_then(|g| g.get("buckets").and_then(|b| b.as_array()))
        .map(|arr| {
            let mut p5 = None;
            let mut pw = None;
            for b in arr {
                let win = b.get("window").and_then(|x| x.as_str()).unwrap_or("");
                let rem = b
                    .get("remaining_fraction")
                    .and_then(|x| x.as_f64())
                    .map(|f| (f * 100.0).clamp(0.0, 100.0).round() as i32);
                if win == "5h" {
                    p5 = rem;
                } else if win == "weekly" {
                    pw = rem;
                }
            }
            match (p5, pw) {
                (Some(a), Some(b)) => format!(" · 3P 5h: {}% · 7d: {}%", a, b),
                _ => String::new(),
            }
        })
        .unwrap_or_default();

    let extract_bucket = |want_win: &str, short_lbl: &str, full_lbl: &str| -> Option<AiUsageWindow> {
        let b = buckets.iter().find(|b| {
            b.get("window").and_then(|x| x.as_str()) == Some(want_win)
                || b.get("id")
                    .and_then(|x| x.as_str())
                    .map(|s| s.ends_with(want_win))
                    .unwrap_or(false)
        })?;
        let rem_frac = b
            .get("remaining_fraction")
            .and_then(|x| x.as_f64())
            .unwrap_or(1.0)
            .clamp(0.0, 1.0) as f32;
        let rem_pct = (rem_frac * 100.0).clamp(0.0, 100.0);
        let used_pct = (100.0 - rem_pct).clamp(0.0, 100.0);
        let reset_ts = b
            .get("reset_time")
            .and_then(|x| x.as_str())
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        let reset_label = if reset_ts > now_secs {
            format_reset_countdown(reset_ts - now_secs)
        } else if rem_pct >= 99.5 {
            "Full".to_string()
        } else {
            full_lbl.to_string()
        };
        Some(AiUsageWindow {
            label: short_lbl.to_string(),
            used_pct,
            remaining_pct: rem_pct,
            ring_fill: rem_frac,
            reset_label,
        })
    };

    let w_5h = extract_bucket("5h", "5h", "5 hours");
    let w_wk = extract_bucket("weekly", "7d", "Weekly")
        .or_else(|| extract_bucket("monthly", "30d", "Monthly"));

    let (outer_w, inner_w) = match (w_wk, w_5h) {
        (Some(out), Some(inn)) => (out, Some(inn)),
        (Some(out), None) => (out, None),
        (None, Some(inn)) => (inn, None),
        (None, None) => return None,
    };

    let plan_label = match &inner_w {
        Some(inn) => format!("{} + {}", inn.label, outer_w.label),
        None => outer_w.label.clone(),
    };
    let detail = match &inner_w {
        Some(inn) => format!(
            "5h: {:.0}% ({}) · {}: {:.0}% ({}){}",
            inn.remaining_pct,
            inn.reset_label,
            outer_w.label,
            outer_w.remaining_pct,
            outer_w.reset_label,
            third_party_note
        ),
        None => format!(
            "{}: {:.0}% left · {}{}",
            outer_w.label, outer_w.remaining_pct, outer_w.reset_label, third_party_note
        ),
    };
    let lead = inner_w.as_ref().unwrap_or(&outer_w);
    Some(AiLimitItem {
        id: "agy".to_string(),
        provider: "agy".to_string(),
        label: "Gemini / AGY".to_string(),
        window: plan_label.clone(),
        plan_label,
        used_pct: lead.used_pct,
        ring_fill: lead.ring_fill,
        center_text: format!("{:.0}%", lead.remaining_pct),
        reset_label: lead.reset_label.clone(),
        detail,
        installed: true,
        outer_window: Some(outer_w),
        inner_window: inner_w,
    })
}

#[derive(Debug, Clone, Default)]
struct HiddenCliOutput {
    ok: bool,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

pub fn is_agy_auth_error(stderr: &str, stdout: &str) -> bool {
    let combined = format!("{} {}", stderr, stdout).to_ascii_lowercase();
    combined.contains("please sign in")
        || combined.contains("not logged in")
        || combined.contains("launch the cli without arguments to sign in")
        || combined.contains("authentication required")
        || combined.contains("unauthenticated")
}

fn build_hidden_cli_env_pairs() -> Vec<(String, String)> {
    let mut env_pairs: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            !k.eq_ignore_ascii_case("WT_SESSION")
                && !k.eq_ignore_ascii_case("WT_PROFILE_ID")
                && !k.eq_ignore_ascii_case("NO_COLOR")
                && !k.eq_ignore_ascii_case("TERM")
                && !k.eq_ignore_ascii_case("CI")
                && !k.eq_ignore_ascii_case("AGY_CLI_DISABLE_AUTO_UPDATE")
                && !k.eq_ignore_ascii_case("AGY_CLI_NONINTERACTIVE_HEADLESS")
                && !k.eq_ignore_ascii_case("AGY_CLI_HIDE_LOGO")
        })
        .collect();
    env_pairs.push(("NO_COLOR".to_string(), "1".to_string()));
    env_pairs.push(("TERM".to_string(), "dumb".to_string()));
    env_pairs.push(("CI".to_string(), "1".to_string()));
    // Prevent `agy.exe` background auto-updater from spawning a detached console / Windows Terminal window.
    // Verified live: `agy.exe` checks exact Go string equality `== "true"` for `AGY_CLI_DISABLE_AUTO_UPDATE`.
    env_pairs.push(("AGY_CLI_DISABLE_AUTO_UPDATE".to_string(), "true".to_string()));
    env_pairs.push(("AGY_CLI_NONINTERACTIVE_HEADLESS".to_string(), "true".to_string()));
    env_pairs.push(("AGY_CLI_HIDE_LOGO".to_string(), "true".to_string()));
    env_pairs
}

/// Runs a native CLI executable completely headlessly on Windows:
/// - explicit `lpApplicationName` (never opens `cmd.exe` for `.exe`)
/// - `CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS | CREATE_SUSPENDED`
/// - `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so ONLY our redirected std handles are inherited
/// - Win32 Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) + explicit `TerminateJobObject` cleanup
/// - bounded pipe reader timeouts so a misbehaving child can never deadlock polling
/// - sanitized environment (`AGY_CLI_DISABLE_AUTO_UPDATE=true`, `AGY_CLI_NONINTERACTIVE_HEADLESS=true`, `AGY_CLI_HIDE_LOGO=true`, `NO_COLOR=1`, `TERM=dumb`, `CI=1`, stripped `WT_SESSION`)
fn run_hidden_cli_blocking(exe: &Path, args: &[&str], timeout: Duration) -> Option<HiddenCliOutput> {
    use std::ffi::OsStr;
    use std::io::Read;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::sync::mpsc;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, SetHandleInformation, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT,
        WAIT_OBJECT_0,
    };
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
        InitializeProcThreadAttributeList, ResumeThread, TerminateProcess,
        UpdateProcThreadAttribute, WaitForSingleObject, CREATE_UNICODE_ENVIRONMENT,
        LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
        STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    };

    fn quote_arg(s: &str) -> String {
        if !s.is_empty() && !s.contains([' ', '\t', '"']) {
            return s.to_string();
        }
        let mut out = String::from("\"");
        let mut bs = 0usize;
        for ch in s.chars() {
            if ch == '\\' {
                bs += 1;
            } else if ch == '"' {
                out.push_str(&"\\".repeat(bs * 2 + 1));
                out.push('"');
                bs = 0;
            } else {
                out.push_str(&"\\".repeat(bs));
                out.push(ch);
                bs = 0;
            }
        }
        out.push_str(&"\\".repeat(bs * 2));
        out.push('"');
        out
    }

    let is_cmd = exe
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if is_cmd {
        // Refuse `.cmd`/`.bat` wrappers for background polling so cmd.exe / Windows Terminal can never flash.
        return None;
    }

    let app_w: Vec<u16> = OsStr::new(exe.as_os_str())
        .encode_wide()
        .chain(Some(0))
        .collect();

    let mut cmdline = quote_arg(&exe.to_string_lossy());
    for a in args {
        cmdline.push(' ');
        cmdline.push_str(&quote_arg(a));
    }
    let mut cmd_w: Vec<u16> = OsStr::new(&cmdline).encode_wide().chain(Some(0)).collect();
    let nul_w: Vec<u16> = OsStr::new("NUL").encode_wide().chain(Some(0)).collect();

    // Build UTF-16 environment block with auto-update disabled & stripped Windows Terminal vars
    let env_pairs = build_hidden_cli_env_pairs();
    let mut env_w: Vec<u16> = Vec::new();
    for (k, v) in env_pairs {
        let entry = format!("{k}={v}");
        env_w.extend(OsStr::new(&entry).encode_wide());
        env_w.push(0);
    }
    env_w.push(0);

    unsafe {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: true.into(),
        };
        let mut out_read = HANDLE::default();
        let mut out_write = HANDLE::default();
        if CreatePipe(&mut out_read, &mut out_write, Some(&sa), 0).is_err() {
            return None;
        }
        let _ = SetHandleInformation(out_read, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));

        let mut err_read = HANDLE::default();
        let mut err_write = HANDLE::default();
        if CreatePipe(&mut err_read, &mut err_write, Some(&sa), 0).is_err() {
            let _ = CloseHandle(out_read);
            let _ = CloseHandle(out_write);
            return None;
        }
        let _ = SetHandleInformation(err_read, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));

        let nul_in = CreateFileW(
            PCWSTR(nul_w.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            Some(&sa),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
        .ok();

        // Restrict inherited handles strictly to [out_write, err_write, nul_in?] via STARTUPINFOEXW.
        let mut inherit_handles: Vec<HANDLE> = vec![out_write, err_write];
        if let Some(h) = nul_in {
            inherit_handles.push(h);
        }
        let mut attr_size: usize = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, Some(0), &mut attr_size);
        let mut attr_buf = vec![0u8; attr_size.max(64)];
        let attr_list = LPPROC_THREAD_ATTRIBUTE_LIST(attr_buf.as_mut_ptr() as *mut _);
        let attr_ok = attr_size > 0
            && InitializeProcThreadAttributeList(Some(attr_list), 1, Some(0), &mut attr_size)
                .is_ok()
            && UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST_RAW,
                Some(inherit_handles.as_ptr() as *const _),
                inherit_handles.len() * std::mem::size_of::<HANDLE>(),
                None,
                None,
            )
            .is_ok();

        let si = STARTUPINFOW {
            cb: if attr_ok {
                std::mem::size_of::<STARTUPINFOEXW>() as u32
            } else {
                std::mem::size_of::<STARTUPINFOW>() as u32
            },
            dwFlags: STARTF_USESHOWWINDOW
                | STARTF_USESTDHANDLES
                | windows::Win32::System::Threading::STARTUPINFOW_FLAGS(STARTF_FORCEOFFFEEDBACK),
            wShowWindow: 0, // SW_HIDE
            hStdOutput: out_write,
            hStdError: err_write,
            hStdInput: nul_in.unwrap_or(HANDLE::default()),
            ..Default::default()
        };

        let si_ex = STARTUPINFOEXW {
            StartupInfo: si,
            lpAttributeList: if attr_ok {
                attr_list
            } else {
                LPPROC_THREAD_ATTRIBUTE_LIST::default()
            },
        };

        let mut pi = PROCESS_INFORMATION::default();
        let base_flags = CREATE_NO_WINDOW
            | BELOW_NORMAL_PRIORITY_CLASS
            | CREATE_SUSPENDED
            | CREATE_UNICODE_ENVIRONMENT.0
            | if attr_ok { EXTENDED_STARTUPINFO_PRESENT } else { 0 };
        let si_ptr: *const STARTUPINFOW = if attr_ok {
            &si_ex as *const STARTUPINFOEXW as *const STARTUPINFOW
        } else {
            &si_ex.StartupInfo
        };

        // Try breaking away from any ambient parent Job first so our kill-on-close Job binds cleanly.
        let mut created = CreateProcessW(
            PCWSTR(app_w.as_ptr()),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            true,
            PROCESS_CREATION_FLAGS(base_flags | CREATE_BREAKAWAY_FROM_JOB),
            Some(env_w.as_ptr() as *const _),
            PCWSTR::null(),
            si_ptr,
            &mut pi,
        );
        if created.is_err() {
            let mut cmd_w2: Vec<u16> = OsStr::new(&cmdline).encode_wide().chain(Some(0)).collect();
            created = CreateProcessW(
                PCWSTR(app_w.as_ptr()),
                Some(PWSTR(cmd_w2.as_mut_ptr())),
                None,
                None,
                true,
                PROCESS_CREATION_FLAGS(base_flags),
                Some(env_w.as_ptr() as *const _),
                PCWSTR::null(),
                si_ptr,
                &mut pi,
            );
            let _ = &mut cmd_w2;
        }

        if attr_ok {
            DeleteProcThreadAttributeList(attr_list);
        }
        let _ = CloseHandle(out_write);
        let _ = CloseHandle(err_write);
        if let Some(h) = nul_in {
            let _ = CloseHandle(h);
        }

        if created.is_err() {
            let _ = CloseHandle(out_read);
            let _ = CloseHandle(err_read);
            let _ = &mut cmdline;
            return None;
        }

        // Attach to a kill-on-close Job Object before resuming so no orphaned child console/daemon lingers.
        let job = CreateJobObjectW(None, PCWSTR::null()).ok();
        if let Some(jh) = job {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                jh,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let _ = AssignProcessToJobObject(jh, pi.hProcess);
        }
        let _ = ResumeThread(pi.hThread);

        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>();
        let out_read_raw = out_read.0 as usize;
        std::thread::spawn(move || {
            let mut file = std::fs::File::from_raw_handle(out_read_raw as _);
            let mut acc = Vec::new();
            let _ = file.read_to_end(&mut acc);
            let _ = out_tx.send(acc);
        });

        let (err_tx, err_rx) = mpsc::channel::<Vec<u8>>();
        let err_read_raw = err_read.0 as usize;
        std::thread::spawn(move || {
            let mut file = std::fs::File::from_raw_handle(err_read_raw as _);
            let mut acc = Vec::new();
            let _ = file.read_to_end(&mut acc);
            let _ = err_tx.send(acc);
        });

        let wait_ms = timeout.as_millis().min(60_000) as u32;
        let wait_res = WaitForSingleObject(pi.hProcess, wait_ms);
        let timed_out = wait_res != WAIT_OBJECT_0;
        let ok = if !timed_out {
            let mut code = 1u32;
            let _ = GetExitCodeProcess(pi.hProcess, &mut code);
            code == 0
        } else {
            let _ = TerminateProcess(pi.hProcess, 1);
            false
        };

        // Always terminate the whole Job tree (including any spawned updater/helper child) so
        // no stray console pops up and write-ends of stdout/stderr pipes close immediately.
        if let Some(jh) = job {
            let _ = TerminateJobObject(jh, 1);
            let _ = CloseHandle(jh);
        }
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);

        // Bounded drain — NEVER deadlock even if a grandchild broke out of the job.
        let out_bytes = out_rx
            .recv_timeout(Duration::from_millis(600))
            .unwrap_or_default();
        let err_bytes = err_rx
            .recv_timeout(Duration::from_millis(300))
            .unwrap_or_default();

        Some(HiddenCliOutput {
            ok,
            stdout: String::from_utf8_lossy(&out_bytes).into_owned(),
            stderr: String::from_utf8_lossy(&err_bytes).into_owned(),
            timed_out,
        })
    }
}

/// `agy usage` takes 9 seconds on a quiet machine and twice that while Antigravity itself is working.
const AGY_USAGE_TIMEOUT: Duration = Duration::from_secs(25);

async fn try_fetch_agy_usage(force_refresh: bool, allow_spawn: bool) -> Option<AiLimitItem> {
    let now_s = now_unix_secs();
    if let Ok(g) = agy_cache().lock() {
        if let Some(cached) = g.as_ref() {
            if !force_refresh {
                let ttl = if cached.item.is_some() {
                    AGY_CACHE_TTL_SECS
                } else if cached.auth_required {
                    AGY_AUTH_BACKOFF_SECS
                } else {
                    AGY_FAIL_BACKOFF_SECS
                };
                if now_s.saturating_sub(cached.attempted_at_secs) < ttl {
                    return cached.item.clone();
                }
            }
            if !allow_spawn {
                return cached.item.clone();
            }
        }
    }
    if !allow_spawn {
        return None;
    }

    if AGY_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return agy_cache()
            .lock()
            .ok()
            .and_then(|g| g.as_ref().and_then(|c| c.item.clone()));
    }

    struct ResetGuard;
    impl Drop for ResetGuard {
        fn drop(&mut self) {
            AGY_IN_FLIGHT.store(false, Ordering::SeqCst);
        }
    }
    let _guard = ResetGuard;

    let Some(agy_bin) = find_binary_path(&["agy.exe"], Some(r"agy\bin\agy.exe")) else {
        if let Ok(mut g) = agy_cache().lock() {
            *g = Some(AgyCacheState {
                attempted_at_secs: now_s,
                item: None,
                auth_required: false,
            });
        }
        return None;
    };

    let cli_out = tokio::task::spawn_blocking(move || {
        run_hidden_cli_blocking(&agy_bin, &["usage", "--json"], AGY_USAGE_TIMEOUT)
    })
    .await
    .ok()
    .flatten();

    let (parsed, auth_req) = match cli_out {
        Some(out) => {
            let p = if out.ok && !out.stdout.trim().is_empty() {
                parse_agy_usage_json(&out.stdout, now_s as i64)
            } else {
                None
            };
            let auth = p.is_none() && is_agy_auth_error(&out.stderr, &out.stdout);
            if p.is_none() {
                let reason = if out.timed_out {
                    format!("timeout ({}s)", AGY_USAGE_TIMEOUT.as_secs())
                } else if auth {
                    "belum login (auth required)".to_string()
                } else {
                    let s = out.stderr.trim();
                    if s.is_empty() {
                        "exit non-zero tanpa output JSON".to_string()
                    } else {
                        s.lines().next().unwrap_or(s).chars().take(120).collect()
                    }
                };
                crate::backend::logfile::append(&format!("[ai_usage] agy usage skipped: {}", reason));
            }
            (p, auth)
        }
        None => (None, false),
    };

    if let Ok(mut g) = agy_cache().lock() {
        // Preserve previous valid reading if a transient poll failed, while still applying backoff
        let kept = parsed.clone().or_else(|| g.as_ref().and_then(|c| c.item.clone()));
        *g = Some(AgyCacheState {
            attempted_at_secs: now_s,
            item: kept.clone(),
            auth_required: auth_req && kept.is_none(),
        });
        return kept;
    }
    parsed
}

pub async fn collect_ai_usage() -> Vec<AiLimitItem> {
    collect_ai_usage_with_options(false, true).await
}

pub async fn collect_ai_usage_fresh() -> Vec<AiLimitItem> {
    collect_ai_usage_with_options(true, true).await
}

pub async fn collect_ai_usage_for_settings(
    show_ai_usage: bool,
    hidden_limits: &[String],
) -> Vec<AiLimitItem> {
    let allow_agy = show_ai_usage && !hidden_limits.iter().any(|h| h == "agy");
    collect_ai_usage_with_options(false, allow_agy).await
}

pub async fn collect_ai_usage_with_options(
    force_refresh: bool,
    allow_agy_spawn: bool,
) -> Vec<AiLimitItem> {
    let home = user_home();
    let home_clone = home.clone();

    let local_fut = tokio::task::spawn_blocking(move || {
        let h = home_clone.as_deref();
        (
            collect_claude_local(h),
            collect_codex_local(h),
            collect_gemini_local(h),
        )
    });
    let agy_fut = try_fetch_agy_usage(force_refresh, allow_agy_spawn);
    let (local_res, agy_item_opt) = tokio::join!(local_fut, agy_fut);
    let (claude_res, codex_res, gemini_res) = local_res.unwrap_or_default();
    let now_s = now_unix_secs() as i64;

    // 1. Antigravity / Gemini (unified single provider item)
    let (gemini_installed, gemini_local) = gemini_res;
    let agy_item = if let Some(item) = agy_item_opt {
        item
    } else if !gemini_installed {
        AiLimitItem {
            id: "agy".to_string(),
            provider: "agy".to_string(),
            label: "Gemini / AGY".to_string(),
            window: "Daily".to_string(),
            plan_label: "Not installed".to_string(),
            used_pct: 0.0,
            ring_fill: 0.0,
            center_text: "-".to_string(),
            reset_label: "Not installed".to_string(),
            detail: "Antigravity / Gemini CLI not detected".to_string(),
            installed: false,
            outer_window: None,
            inner_window: None,
        }
    } else if gemini_local.reqs_today > 0 {
        let used_pct =
            (gemini_local.reqs_today as f32 / GEMINI_DAILY_REQ_LIMIT * 100.0).clamp(0.0, 100.0);
        let rem_pct = (100.0 - used_pct).clamp(0.0, 100.0);
        let outer = AiUsageWindow {
            label: "Daily".to_string(),
            used_pct,
            remaining_pct: rem_pct,
            ring_fill: (rem_pct / 100.0).clamp(0.05, 1.0),
            reset_label: format!("{}/1k day", gemini_local.reqs_today),
        };
        AiLimitItem {
            id: "agy".to_string(),
            provider: "agy".to_string(),
            label: "Gemini / AGY".to_string(),
            window: "Daily".to_string(),
            plan_label: "Daily".to_string(),
            used_pct,
            ring_fill: outer.ring_fill,
            center_text: format!("{:.0}%", rem_pct),
            reset_label: outer.reset_label.clone(),
            detail: format!(
                "Daily · Today: {} req ({} tok) · 7d: {} tok",
                gemini_local.reqs_today,
                fmt_compact_tokens(gemini_local.tokens_today),
                fmt_compact_tokens(gemini_local.tokens_week)
            ),
            installed: true,
            outer_window: Some(outer),
            inner_window: None,
        }
    } else {
        let agy_auth_needed = gemini_local.has_agy
            && agy_cache()
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|c| c.auth_required))
                .unwrap_or(false);
        let outer = AiUsageWindow {
            label: "Daily".to_string(),
            used_pct: 0.0,
            remaining_pct: if agy_auth_needed { 0.0 } else { 100.0 },
            ring_fill: if agy_auth_needed { 0.0 } else { 1.0 },
            reset_label: if agy_auth_needed {
                "Sign in".to_string()
            } else {
                "Ready".to_string()
            },
        };
        AiLimitItem {
            id: "agy".to_string(),
            provider: "agy".to_string(),
            label: "Gemini / AGY".to_string(),
            window: "Daily".to_string(),
            plan_label: if gemini_local.has_agy {
                "Antigravity".to_string()
            } else {
                "Daily".to_string()
            },
            used_pct: 0.0,
            ring_fill: outer.ring_fill,
            center_text: if agy_auth_needed {
                "Login".to_string()
            } else {
                "100%".to_string()
            },
            reset_label: outer.reset_label.clone(),
            detail: if agy_auth_needed {
                "Antigravity belum login · jalankan 'agy' di terminal untuk kuota live".to_string()
            } else {
                "Antigravity / Gemini terdeteksi · Belum ada request hari ini".to_string()
            },
            installed: true,
            outer_window: Some(outer),
            inner_window: None,
        }
    };

    // 2. OpenAI Codex / GPT (unified single provider item with smart plan auto-detection)
    let (codex_installed, codex_snap) = codex_res;
    let codex_item = if !codex_installed {
        AiLimitItem {
            id: "codex".to_string(),
            provider: "codex".to_string(),
            label: "GPT / Codex".to_string(),
            window: "Quota".to_string(),
            plan_label: "Not installed".to_string(),
            used_pct: 0.0,
            ring_fill: 0.0,
            center_text: "-".to_string(),
            reset_label: "Not installed".to_string(),
            detail: "OpenAI Codex CLI not detected".to_string(),
            installed: false,
            outer_window: None,
            inner_window: None,
        }
    } else if let Some(snap) = codex_snap {
        build_codex_limit_item(&snap, now_s)
    } else {
        let outer = AiUsageWindow {
            label: "Quota".to_string(),
            used_pct: 0.0,
            remaining_pct: 100.0,
            ring_fill: 0.0,
            reset_label: "Ready".to_string(),
        };
        AiLimitItem {
            id: "codex".to_string(),
            provider: "codex".to_string(),
            label: "GPT / Codex".to_string(),
            window: "Local".to_string(),
            plan_label: "Detected".to_string(),
            used_pct: 0.0,
            ring_fill: 0.0,
            center_text: "Ready".to_string(),
            reset_label: "Detected".to_string(),
            detail: "OpenAI Codex CLI detected · No rate-limit data yet".to_string(),
            installed: true,
            outer_window: Some(outer),
            inner_window: None,
        }
    };

    // 3. Claude Code (unified single provider item with smart plan auto-detection)
    let (claude_installed, claude_local) = claude_res;
    let claude_item = if !claude_installed {
        AiLimitItem {
            id: "claude".to_string(),
            provider: "claude".to_string(),
            label: "Claude".to_string(),
            window: "5h + 7d".to_string(),
            plan_label: "Not installed".to_string(),
            used_pct: 0.0,
            ring_fill: 0.0,
            center_text: "-".to_string(),
            reset_label: "Not installed".to_string(),
            detail: "Claude Code not detected".to_string(),
            installed: false,
            outer_window: None,
            inner_window: None,
        }
    } else if let Some(oauth) = try_fetch_claude_oauth_quota(home.as_deref()).await {
        let to_win = |w: &ClaudeOAuthWindow| -> AiUsageWindow {
            let rem = (100.0 - w.used_pct).clamp(0.0, 100.0);
            let reset = w
                .resets_at_secs
                .map(|r| format_reset_countdown(r as i64 - now_s))
                .unwrap_or_else(|| w.label.clone());
            AiUsageWindow {
                label: w.label.clone(),
                used_pct: w.used_pct,
                remaining_pct: rem,
                ring_fill: (rem / 100.0).clamp(0.0, 1.0),
                reset_label: reset,
            }
        };
        let long_w = oauth.seven_day.as_ref().or(oauth.monthly.as_ref()).map(to_win);
        let short_w = oauth.five_hour.as_ref().map(to_win);
        let (outer_w, inner_w) = match (long_w, short_w) {
            (Some(out), Some(inn)) => (out, Some(inn)),
            (Some(out), None) => (out, None),
            (None, Some(inn)) => (inn, None),
            (None, None) => (
                AiUsageWindow {
                    label: "Quota".to_string(),
                    used_pct: 0.0,
                    remaining_pct: 100.0,
                    ring_fill: 1.0,
                    reset_label: "Ready".to_string(),
                },
                None,
            ),
        };
        let plan_label = match &inner_w {
            Some(inn) => format!("{} + {}", inn.label, outer_w.label),
            None => format!("{} only", outer_w.label),
        };
        let detail = match &inner_w {
            Some(inn) => format!(
                "{} · {}: {:.0}% ({}) · {}: {:.0}% ({})",
                plan_label,
                inn.label,
                inn.remaining_pct,
                inn.reset_label,
                outer_w.label,
                outer_w.remaining_pct,
                outer_w.reset_label
            ),
            None => format!(
                "{} · {}: {:.0}% left · {}",
                plan_label, outer_w.label, outer_w.remaining_pct, outer_w.reset_label
            ),
        };
        let lead = inner_w.as_ref().unwrap_or(&outer_w);
        AiLimitItem {
            id: "claude".to_string(),
            provider: "claude".to_string(),
            label: "Claude".to_string(),
            window: plan_label.clone(),
            plan_label,
            used_pct: lead.used_pct,
            ring_fill: lead.ring_fill,
            center_text: format!("{:.0}%", lead.remaining_pct),
            reset_label: lead.reset_label.clone(),
            detail,
            installed: true,
            outer_window: Some(outer_w),
            inner_window: inner_w,
        }
    } else if claude_local.tokens_5h > 0 {
        let pct = (claude_local.tokens_5h as f32 / CLAUDE_5H_REF_TOKENS * 100.0).clamp(4.0, 100.0);
        let rem = (100.0 - pct).clamp(0.0, 100.0);
        let tok_s = fmt_compact_tokens(claude_local.tokens_5h);
        let outer = AiUsageWindow {
            label: "5h".to_string(),
            used_pct: pct,
            remaining_pct: rem,
            ring_fill: (rem / 100.0).clamp(0.10, 0.96),
            reset_label: format!("{} tok", tok_s),
        };
        AiLimitItem {
            id: "claude".to_string(),
            provider: "claude".to_string(),
            label: "Claude".to_string(),
            window: "5h (local)".to_string(),
            plan_label: "Local 5h".to_string(),
            used_pct: pct,
            ring_fill: outer.ring_fill,
            center_text: format!("{:.0}%", rem),
            reset_label: outer.reset_label.clone(),
            detail: format!(
                "Detected · 5h: {} tok ({} msg) · Today: {} tok",
                tok_s,
                claude_local.msgs_5h,
                fmt_compact_tokens(claude_local.tokens_today)
            ),
            installed: true,
            outer_window: Some(outer),
            inner_window: None,
        }
    } else {
        let outer = AiUsageWindow {
            label: "Local".to_string(),
            used_pct: 0.0,
            remaining_pct: 100.0,
            ring_fill: 0.0,
            reset_label: "Ready".to_string(),
        };
        AiLimitItem {
            id: "claude".to_string(),
            provider: "claude".to_string(),
            label: "Claude".to_string(),
            window: "Local".to_string(),
            plan_label: "Detected".to_string(),
            used_pct: 0.0,
            ring_fill: 0.0,
            center_text: "Ready".to_string(),
            reset_label: "Detected".to_string(),
            detail: "Claude Code detected · No active session in the last 5h".to_string(),
            installed: true,
            outer_window: Some(outer),
            inner_window: None,
        }
    };

    vec![agy_item, codex_item, claude_item]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parses_codex_plus_dual_window_and_free_30d_plan() {
        let now_s = 1_794_800_000i64;
        let plus_sample = r#"{"timestamp":"2026-10-19T08:20:00Z","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":15800}},"rate_limits":{"plan_type":"plus","primary":{"used_percent":35.0,"window_minutes":300,"resets_at":1794809000},"secondary":{"used_percent":20.0,"window_minutes":10080,"resets_at":1795200000}}}}"#;
        let snap_plus = parse_codex_session_jsonl(plus_sample).expect("must parse dual-window plus");
        let item_plus = build_codex_limit_item(&snap_plus, now_s);
        assert_eq!(item_plus.id, "codex");
        assert!(item_plus.inner_window.is_some());
        assert!(item_plus.outer_window.is_some());
        assert_eq!(item_plus.inner_window.as_ref().unwrap().label, "5h");
        assert_eq!(item_plus.outer_window.as_ref().unwrap().label, "7d");
        assert!(item_plus.plan_label.contains("Plus"));

        // ChatGPT/Codex Free: 30-day monthly window ONLY (no 5h inner ring!)
        let free_sample = r#"{"timestamp":"2026-10-19T08:15:00Z","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":12400}},"rate_limits":{"plan_type":"free","primary":{"used_percent":79.0,"window_minutes":43200,"resets_at":1796883579}}}}"#;
        let snap_free = parse_codex_session_jsonl(free_sample).expect("must parse free 30d");
        let item_free = build_codex_limit_item(&snap_free, now_s);
        assert!(item_free.inner_window.is_none());
        assert_eq!(item_free.outer_window.as_ref().unwrap().label, "30d");
        assert!(item_free.plan_label.contains("Free"));
    }

    #[test]
    fn parses_claude_oauth_dual_vs_weekly_only() {
        let now_utc = Utc.with_ymd_and_hms(2026, 12, 4, 11, 0, 0).unwrap();
        let r5 = (now_utc + ChronoDur::hours(3)).to_rfc3339();
        let r7 = (now_utc + ChronoDur::days(4)).to_rfc3339();

        let both = serde_json::json!({
            "five_hour": { "utilization": 25.0, "resets_at": r5 },
            "seven_day": { "utilization": 12.0, "resets_at": r7 }
        });
        let item_both = parse_claude_oauth_usage_json(&both, now_utc.timestamp()).unwrap();
        assert_eq!(item_both.inner_window.as_ref().unwrap().label, "5h");
        assert_eq!(item_both.outer_window.as_ref().unwrap().label, "7d");

        // Claude Ultra / weekly-only plan without 5-hour limit
        let weekly_only = serde_json::json!({
            "seven_day": { "utilization": 40.0, "resets_at": r7 }
        });
        let item_wk = parse_claude_oauth_usage_json(&weekly_only, now_utc.timestamp()).unwrap();
        assert!(item_wk.inner_window.is_none());
        assert_eq!(item_wk.outer_window.as_ref().unwrap().label, "7d");
    }

    #[test]
    fn parses_agy_usage_json_unified_concentric() {
        let now_utc = Utc.with_ymd_and_hms(2026, 12, 4, 11, 0, 0).unwrap();
        let reset_5h = (now_utc + ChronoDur::hours(4) + ChronoDur::minutes(4)).to_rfc3339();
        let reset_wk = (now_utc + ChronoDur::days(6) + ChronoDur::hours(23)).to_rfc3339();
        let sample = serde_json::json!({
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                {
                                    "id": "gemini-weekly",
                                    "window": "weekly",
                                    "remaining_fraction": 0.89616,
                                    "reset_time": reset_wk
                                },
                                {
                                    "id": "gemini-5h",
                                    "window": "5h",
                                    "remaining_fraction": 0.63565,
                                    "reset_time": reset_5h
                                }
                            ]
                        }
                    ]
                }
            }
        })
        .to_string();

        let item = parse_agy_usage_json(&sample, now_utc.timestamp()).expect("must parse agy");
        assert_eq!(item.id, "agy");
        let inn = item.inner_window.as_ref().unwrap();
        let out = item.outer_window.as_ref().unwrap();
        assert_eq!(inn.label, "5h");
        assert_eq!(out.label, "7d");
        assert!((inn.ring_fill - 0.63565).abs() < 0.001);
        assert!((out.ring_fill - 0.89616).abs() < 0.001);
        assert_eq!(inn.reset_label, "Resets in 4h 4m");
        assert_eq!(out.reset_label, "Resets in 6d 23h");
    }

    #[test]
    fn parses_claude_jsonl_dedup_and_skips_synthetic() {
        let now_utc = Utc.with_ymd_and_hms(2026, 9, 2, 12, 0, 0).unwrap();
        let today = now_utc.with_timezone(&Local).date_naive();
        let ts_recent = (now_utc - ChronoDur::hours(1)).to_rfc3339();
        let sample = format!(
            "{}\n{}\n{}\n",
            serde_json::json!({"type":"assistant","timestamp":ts_recent,"message":{"id":"m1","model":"claude-sonnet-4","usage":{"input_tokens":1000,"output_tokens":500}}}),
            serde_json::json!({"type":"assistant","timestamp":ts_recent,"message":{"id":"m1","model":"claude-sonnet-4","usage":{"input_tokens":1000,"output_tokens":500}}}),
            serde_json::json!({"type":"assistant","timestamp":ts_recent,"message":{"id":"m_syn","model":"<synthetic>","usage":{"input_tokens":9999,"output_tokens":9999}}})
        );
        let mut seen = HashSet::new();
        let mut acc = ClaudeLocalUsage::default();
        accumulate_claude_jsonl(&sample, now_utc, today, &mut seen, &mut acc);
        assert_eq!(acc.msgs_5h, 1);
        assert_eq!(acc.tokens_5h, 1500);
    }

    #[test]
    fn agy_auth_error_and_prefixed_json_and_env_disables_updater() {
        assert!(is_agy_auth_error(
            "Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.",
            ""
        ));
        assert!(!is_agy_auth_error("", "{\"status\":\"SUCCESS\"}"));

        let now_utc = Utc.with_ymd_and_hms(2026, 12, 4, 11, 0, 0).unwrap();
        let noisy = format!(
            "Warning: transient notice\n{}",
            serde_json::json!({
                "status": "SUCCESS",
                "command": {
                    "data": {
                        "groups": [{
                            "name": "Gemini Models",
                            "buckets": [{
                                "id": "gemini-5h",
                                "window": "5h",
                                "remaining_fraction": 0.75
                            }]
                        }]
                    }
                }
            })
        );
        let item = parse_agy_usage_json(&noisy, now_utc.timestamp()).expect("extract JSON after warning");
        assert_eq!(item.id, "agy");
        assert!((item.ring_fill - 0.75).abs() < 0.01);

        let env_pairs = build_hidden_cli_env_pairs();
        assert!(env_pairs.iter().any(|(k, v)| k == "AGY_CLI_DISABLE_AUTO_UPDATE" && v == "true"));
        assert!(env_pairs.iter().any(|(k, v)| k == "AGY_CLI_NONINTERACTIVE_HEADLESS" && v == "true"));
        assert!(!env_pairs.iter().any(|(k, _)| k.eq_ignore_ascii_case("WT_SESSION")));

        if let Some(agy) = find_binary_path(&["agy.exe"], Some(r"agy\bin\agy.exe")) {
            let t0 = std::time::Instant::now();
            let out = run_hidden_cli_blocking(&agy, &["usage", "--json"], AGY_USAGE_TIMEOUT)
                .expect("hidden CLI should execute without failing spawn");
            assert!(!out.timed_out, "agy usage --json should not hang");
            assert!(t0.elapsed() < AGY_USAGE_TIMEOUT);
        }
    }
}
